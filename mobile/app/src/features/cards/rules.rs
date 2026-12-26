//! One duel: the rules of Card Duelist, for two sides that both use only [`Act`]s. On the PC the
//! game's own program plays it, so nothing here talks to the server.
//!
//! A turn: the ready phase (two cards, but not in the match's first turn; zapped cards ready, stunned
//! ones zapped); the set phase (one card into the inventory, whose cards are the coins for creatures
//! and actions); the go phase
//! (creatures hunt where nobody stands opposite, or attack who does). In a battle both sides play
//! tricks for stars until both pass; then each flips a card, whose gems count and set off power-ups.
//! The first with twelve scored cards wins. The rules are from the game's tutorial and card texts;
//! what neither says is marked (R).
use super::instead::Fate;
use super::words::{Ability, Better, Cost, Do, Happening, Known, Per, Pick, Sort, State, When, Who};
use fr_assets::tcg::Kind;
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::Arc,
};

pub const COLUMNS: usize = 3;
pub const GOAL: usize = 12;
/// The avatar's own numbers in the card files (91325, 91326 and 91329); (R) which is which.
const MOST_IN_HAND: usize = 8;
const DRAWS: usize = 2;
const FIRST_HAND: usize = 6;
/// (R) A turn that changes hands this often ends as the points stand, so no duel goes on for ever.
const MOST_TURNS: u32 = 200;
/// (R) More than any turn needs: a card that sets itself off again cannot stop the game.
const MOST_JOBS: u32 = 500;

/// A card of this duel, by its place in [`Duel::things`].
pub type Id = usize;

#[derive(Debug, Clone)]
pub struct Thing {
    pub known: Arc<Known>,
    pub owner: usize,
    pub zapped: bool,
    pub stunned: bool,
    /// Cards that lie face down beneath it, the last one on top.
    pub under: Vec<Id>,
    /// Only for the inventory.
    pub open: bool,
    /// Attack and defense until the end of the turn, and of the battle.
    pub(super) turn: (i32, i32),
    pub(super) battle: (i32, i32),
    pub(super) shield: bool,
    /// Defense it gives as long as it is zapped: to one creature, or to all its allies.
    pub(super) lent: Vec<(Option<Id>, i32)>,
}

#[derive(Debug, Clone, Default)]
pub struct Side {
    pub deck: Vec<Id>,
    pub hand: Vec<Id>,
    pub inventory: Vec<Id>,
    pub field: [Option<Id>; COLUMNS],
    pub piles: [Vec<Id>; COLUMNS],
    pub discard: Vec<Id>,
    pub coins: i32,
    /// This turn's card for the inventory is in it.
    pub placed: bool,
}

impl Side {
    pub fn score(&self) -> usize {
        self.piles.iter().map(Vec::len).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Both may change their first hand once.
    Hands,
    Set,
    Go,
    Over,
}

#[derive(Debug, Clone)]
pub struct Battle {
    pub column: usize,
    pub attacker: Id,
    pub defender: Id,
    pub stars: [i32; 2],
    /// Whose word it is.
    pub next: usize,
    passed: u32,
    /// Cards that each flips beyond the first.
    pub extra: [i32; 2],
    /// The cards both flipped; empty while tricks are played.
    pub flipped: [Vec<Id>; 2],
    pub gems: [[i32; 4]; 2],
    /// The flips are on the table: `Act::Settle` ends the battle.
    pub shown: bool,
    no_tricks: bool,
    nobody_dies: bool,
    nobody_scores: bool,
    /// Whose gems all count as red ones.
    pub(super) red: [bool; 2],
    /// Who is not destroyed in a tie.
    pub(super) even: Vec<Id>,
    /// What follows when the card's side flips so many gems.
    pub(super) many: Vec<(Id, i32, Vec<Do>)>,
    /// What follows when the card's side wins by so much.
    pub(super) wins: Vec<(Id, i32, Vec<Do>)>,
    /// What the winner gets, whoever it is.
    pub(super) prizes: Vec<(Id, Vec<Do>)>,
    pub(super) then: Vec<(Id, Vec<Do>)>,
    after: Vec<Id>,
    /// Played by each side.
    pub(super) tricks: [i32; 2],
    /// Attack and defense for a creature by each trick of its side beyond so many.
    pub(super) growing: Vec<(Id, (i32, i32), i32)>,
}

/// Where and between whom a battle is or was.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fight {
    pub column: usize,
    pub attacker: Id,
    pub defender: Id,
    /// By how much it was won.
    pub margin: i32,
}

/// Something that is to happen, on behalf of a card.
#[derive(Debug, Clone)]
pub(super) struct Job {
    pub does: Do,
    pub source: Id,
    pub side: usize,
    /// Whom the event that set it off is about.
    pub about: Option<Id>,
    /// Where the card stood then; it may be gone by now.
    pub stood: Option<usize>,
    /// And where the one stood that it is about.
    pub place: Option<usize>,
    /// Who has been chosen for it already.
    pub done: Vec<Id>,
}

/// A side has to choose one of these before anything goes on.
#[derive(Debug, Clone)]
pub struct Ask {
    pub side: usize,
    pub from: Vec<Id>,
    pub what: Cow<'static, str>,
    /// It may choose none.
    pub optional: bool,
    pub(super) job: Job,
}

impl Ask {
    /// Nothing to choose from: only whether the card itself shall do it.
    pub fn yes_or_no(&self) -> bool {
        self.optional && self.from[..] == [self.job.source]
    }

    /// Not a card is chosen but a place, if this names some: `from` and the answer are places.
    pub fn spots(&self) -> Option<Spots> {
        match self.job.does {
            Do::MoveTo(id) | Do::Enter(id, _) => Some(Spots::Field(id)),
            Do::Peek => Some(Spots::Decks),
            Do::Rob(_) | Do::Repile(_) | Do::PileFrom(_) | Do::RepileThat => Some(Spots::Piles),
            _ => None,
        }
    }

    /// The card that names a price, unless the question is about that card alone.
    pub fn priced(&self) -> Option<Id> {
        matches!(self.job.does, Do::May(..) | Do::Exchange { .. } | Do::Trade(..) | Do::Price(..) | Do::Instead(..)).then_some(self.job.source)
    }

    /// Whether the chosen card of the hand is given away.
    pub fn gives(&self) -> bool {
        match &self.job.does {
            Do::Discard(_) | Do::Trade(..) | Do::Exchange { .. } | Do::OnDeck(..) | Do::Bury(_) => true,
            Do::Price(costs, _) => matches!(costs.first(), Some(Cost::Give(..) | Cost::Reveal(_))),
            Do::May(costs, _) | Do::Instead(_, costs, _) => costs.iter().any(|cost| matches!(cost, Cost::Discard(_) | Cost::Give(..))),
            _ => false,
        }
    }

    /// The words for one more look at a card: to put it away, and to leave it where it was.
    pub fn looks(&self) -> Option<(&'static str, &'static str)> {
        match self.job.does {
            Do::Weigh => Some(("Discard it", "Put it back")),
            Do::Seen(_) => Some(("Put it back", "")),
            _ => None,
        }
    }

    /// The cards on top of the decks that the side may know while it answers.
    pub(super) fn known(&self) -> [usize; 2] {
        let mut known = [0; 2];
        match self.job.does {
            Do::Weigh => known[self.side] = 1,
            Do::Seen(side) => known[side] = 1,
            Do::Arrange(count) => known[self.side] = count as usize,
            _ => {}
        }
        known
    }

    /// Whether as many are taken as the side likes, for nothing.
    pub fn endless(&self) -> bool {
        matches!(self.job.does, Do::OnDeck(_, _, true))
    }

    /// How many cards were given already, for something that is counted by them.
    pub fn given(&self) -> i32 {
        if let Do::Exchange { given, .. } = &self.job.does { *given } else { 0 }
    }
}

/// What places a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spots {
    /// The columns of this creature's side.
    Field(Id),
    /// The score piles of both sides: see [`pile`].
    Piles,
    /// The decks of the sides with these numbers.
    Decks,
}

/// The number of a score pile among those of both sides.
pub fn pile(side: usize, column: usize) -> Id {
    side * COLUMNS + column
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Keep,
    Redraw,
    /// A card from the hand into the inventory.
    Place(Id),
    /// A creature from the hand into a column.
    Play(Id, usize),
    /// The nth ability of a card in play.
    Use(Id, usize),
    Go,
    Hunt(usize),
    Attack(usize),
    Trick(Id),
    Pass,
    /// Look no longer at the flipped cards.
    Settle,
    End,
    Choose(Option<Id>),
}

pub type Refused = &'static str;

#[derive(Debug, Clone)]
pub struct Duel {
    pub things: Vec<Thing>,
    pub sides: [Side; 2],
    pub active: usize,
    pub stage: Stage,
    pub battle: Option<Battle>,
    pub ask: Option<Ask>,
    pub winner: Option<usize>,
    /// Neither has won, though [`Self::winner`] then names the opponent.
    pub tie: bool,
    /// What happened, newest last, for the player to read. "You" is side 0.
    pub log: Vec<String>,
    kept: [bool; 2],
    pub(super) jobs: VecDeque<Job>,
    /// The battle that is just over, for what it still sets off.
    pub(super) last: Option<Fight>,
    /// Of the job that runs: see [`Job`].
    pub(super) about: Option<Id>,
    pub(super) stood: Option<usize>,
    pub(super) place: Option<usize>,
    /// Creatures that are destroyed at the end of the turn.
    pub(super) doomed: Vec<Id>,
    /// The cards that were last flipped outside of a battle.
    pub(super) turned: Vec<Id>,
    turns: u32,
    /// The turn ends as soon as enough cards are discarded.
    ending: bool,
    seed: u64,
}

impl Duel {
    /// `first` begins.
    pub fn new(decks: [Vec<Arc<Known>>; 2], first: usize, seed: u64) -> Self {
        let mut duel = Self {
            things: Vec::new(),
            sides: Default::default(),
            active: first & 1,
            stage: Stage::Hands,
            battle: None,
            ask: None,
            winner: None,
            tie: false,
            log: Vec::new(),
            kept: [false; 2],
            jobs: VecDeque::new(),
            last: None,
            about: None,
            stood: None,
            place: None,
            doomed: Vec::new(),
            turned: Vec::new(),
            turns: 0,
            ending: false,
            seed: seed | 1,
        };
        for (owner, deck) in decks.into_iter().enumerate() {
            for known in deck {
                duel.sides[owner].deck.push(duel.things.len());
                duel.things.push(Thing {
                    known,
                    owner,
                    zapped: false,
                    stunned: false,
                    under: Vec::new(),
                    open: false,
                    turn: (0, 0),
                    battle: (0, 0),
                    shield: false,
                    lent: Vec::new(),
                });
            }
            duel.shuffle(owner);
            duel.draw(owner, FIRST_HAND);
        }
        duel
    }

    pub(super) fn random(&mut self, below: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % below.max(1) as u64) as usize
    }

    pub(super) fn shuffle(&mut self, side: usize) {
        for i in (1..self.sides[side].deck.len()).rev() {
            let other = self.random(i + 1);
            self.sides[side].deck.swap(i, other);
        }
    }

    /// The next card of a deck. The discard pile becomes a new deck as soon as the last one is taken.
    pub(super) fn top(&mut self, side: usize) -> Option<Id> {
        self.refill(side);
        let card = self.sides[side].deck.pop();
        self.refill(side);
        card
    }

    fn refill(&mut self, side: usize) {
        if self.sides[side].deck.is_empty() {
            self.sides[side].deck = std::mem::take(&mut self.sides[side].discard);
            self.shuffle(side);
        }
    }

    pub(super) fn draw(&mut self, side: usize, count: usize) {
        for _ in 0..count {
            let Some(card) = self.top(side) else { return };
            self.sides[side].hand.push(card);
        }
    }

    pub fn known(&self, id: Id) -> &Arc<Known> {
        &self.things[id].known
    }

    fn name(&self, id: Id) -> &str {
        &self.things[id].known.card.title
    }

    pub fn column(&self, id: Id) -> Option<usize> {
        self.sides[self.things[id].owner].field.iter().position(|one| *one == Some(id))
    }

    pub fn foe(&self, id: Id) -> Option<Id> {
        self.sides[1 - self.things[id].owner].field[self.column(id)?]
    }

    /// Who stands in a creature's way. "A stunned creature can't be attacked, and foes can hunt past it without
    /// battling", says the game's help.
    pub fn guard(&self, id: Id) -> Option<Id> {
        self.foe(id).filter(|foe| !self.is(*foe, State::Stunned))
    }

    pub(super) fn creatures(&self, side: usize) -> impl Iterator<Item = Id> + '_ {
        self.sides[side].field.iter().flatten().copied()
    }

    /// The cards whose text counts: creatures, and open cards of the inventories.
    pub(super) fn in_play(&self) -> Vec<Id> {
        let of = |side: usize| {
            let open = self.sides[side].inventory.iter().copied().filter(|id| self.things[*id].open);
            self.creatures(side).chain(open)
        };
        of(self.active).chain(of(1 - self.active)).collect()
    }

    pub(super) fn fighter(&self, side: usize) -> Option<Id> {
        let fight = self.fight()?;
        [fight.attacker, fight.defender].into_iter().find(|id| self.things[*id].owner == side)
    }

    /// Whether a creature is one of those a text of `source` means.
    pub(super) fn meant(&self, who: &Who, source: Id, id: Id) -> bool {
        if who.opposite {
            let ally = Who { opposite: false, ..*who };
            return self.foe(id).is_some_and(|foe| self.meant(&ally, source, foe));
        }
        let thing = &self.things[id];
        let side = self.things[source].owner;
        let place = match who.pick {
            Pick::Me => id == source,
            Pick::Foe => self.my_foe(source) == Some(id),
            Pick::Fighter => self.fighter(thing.owner) == Some(id),
            Pick::That => self.about == Some(id),
            Pick::One | Pick::All => true,
        };
        place
            && (who.anyone || (thing.owner == side) == who.mine)
            && !(who.others && self.itself(source, id))
            && who.sort.is_none_or(|sort| sort.is(&thing.known.card))
            && who.state.is_none_or(|state| self.is(id, state))
            && who.attacking.is_none_or(|attacking| {
                self.fight().is_some_and(|fight| id == if attacking { fight.attacker } else { fight.defender })
            })
            && who.most_defense.is_none_or(|most| self.power(id).1 <= most)
            && !(who.weaker && self.power(id).1 > self.power(source).0)
            && !(who.elsewhere && self.column(id) == self.column(source).or(self.fight().map(|fight| fight.column)))
            && self.narrows(who, source, id)
    }

    pub(super) fn is(&self, id: Id, state: State) -> bool {
        let thing = &self.things[id];
        match state {
            State::Ready => !thing.zapped && !thing.stunned,
            State::Zapped => thing.zapped || thing.stunned,
            State::Stunned => thing.stunned,
        }
    }

    pub(super) fn all_meant(&self, who: &Who, source: Id) -> Vec<Id> {
        let side = self.things[source].owner;
        let of = if who.mine != who.opposite { side } else { 1 - side };
        let others = who.anyone.then(|| self.creatures(1 - of)).into_iter().flatten();
        let mut found: Vec<Id> = self.creatures(of).chain(others).filter(|id| self.meant(who, source, *id)).collect();
        // A card in the inventory can mean itself, and so can one that is out of play by now.
        if who.pick == Pick::Me && found.is_empty() {
            found.push(source);
        }
        found
    }

    pub(super) fn per(&self, per: Per, id: Id, source: Id) -> i32 {
        let owner = self.things[id].owner;
        let mine = &self.sides[self.things[source].owner];
        let open = |want: &dyn Fn(&Thing) -> bool| {
            mine.inventory.iter().filter(|id| self.things[**id].open && want(&self.things[**id])).count()
        };
        let pile = |side: usize| self.column(id).map_or(0, |column| self.sides[side].piles[column].len());
        (match per {
            Per::Once => 1,
            Per::Resource(sort) => open(&|thing| sort.is_none_or(|sort| sort.is(&thing.known.card))),
            Per::ZappedResource => open(&|thing| thing.zapped),
            Per::Pile => pile(owner),
            Per::FoePile => pile(1 - owner),
            Per::Ally => self.creatures(owner).count().saturating_sub(1),
            Per::Creatures(who) => self.all_meant(&who, source).len(),
            Per::Hand(own) => self.sides[if own { self.things[source].owner } else { 1 - self.things[source].owner }].hand.len(),
            Per::Discarded(kind) => mine.discard.iter().filter(|id| self.known(**id).card.kind == kind).count(),
            // Those to come count as they are played: `Battle::growing`.
            Per::Tricks { .. } => self.battle.as_ref().map_or(0, |battle| battle.tricks[self.things[source].owner]) as usize,
            Per::Beneath => self.things[id].under.len(),
            Per::BeneathFighter => self.fighter(self.things[source].owner).map_or(0, |id| self.things[id].under.len()),
            Per::Stacked => self.creatures(self.things[source].owner).map(|id| self.things[id].under.len()).sum(),
            Per::Flipped(row) => {
                let gems = self.battle.as_ref().map_or([0; 4], |battle| battle.gems[self.things[source].owner]);
                return row.iter().zip(gems).filter(|(each, _)| **each > 0).map(|(each, have)| have / each).min().unwrap_or(0);
            }
            Per::Its(whose, what) => return self.its(whose, what, id, source),
        }) as i32
    }

    pub(super) fn holds(&self, ability: &Ability, source: Id) -> bool {
        let owner = self.things[source].owner;
        let scored = |side: usize, least: i32| {
            least == 0 || self.column(source).is_some_and(|column| self.sides[side].piles[column].len() >= least as usize)
        };
        scored(owner, ability.collect) && scored(1 - owner, ability.plunder)
    }

    /// The rules in play that hold all the time, with whose they are.
    pub(super) fn always(&self) -> impl Iterator<Item = (Id, &Do)> {
        self.in_play().into_iter().flat_map(move |source| {
            let holds = move |ability: &&Ability| {
                matches!(ability.when, When::Always(state) if state.is_none_or(|state| self.is(source, state)))
                    && self.holds(ability, source)
            };
            self.things[source].known.abilities.iter().filter(holds).flat_map(move |one| one.does.iter().map(move |does| (source, does)))
        })
    }

    /// What a creature has printed on it.
    pub fn printed(&self, id: Id) -> (i32, i32) {
        let card = &self.things[id].known.card;
        (card.attack, card.defense)
    }

    /// Attack and defense now.
    pub fn power(&self, id: Id) -> (i32, i32) {
        let thing = &self.things[id];
        let (mut attack, mut defense) = self.printed(id);
        attack += thing.turn.0 + thing.battle.0;
        defense += thing.turn.1 + thing.battle.1;
        if self.column(id).is_none() {
            return (attack, defense);
        }
        for (source, does) in self.always() {
            let Do::Buff { who, attack: a, defense: d, per, better, .. } = does else { continue };
            // By the defense a creature has nothing can be meant here: that would go round in circles.
            if who.most_defense.is_none() && !who.weaker && who.frail.is_none() && self.meant(who, source, id) {
                let (a, d) = self.amount(id, (*a, *d), better);
                let times = self.per(*per, id, source);
                attack += a * times;
                defense += d * times;
            }
        }
        let (a, d) = self.beyond(id);
        ((attack + a).max(0), (defense + d).max(0))
    }

    fn amount(&self, id: Id, usual: (i32, i32), better: &Option<(Better, i32, i32)>) -> (i32, i32) {
        match better {
            Some((better, a, d)) if self.better(*better, id) => (*a, *d),
            _ => usual,
        }
    }

    pub(super) fn shielded(&self, id: Id) -> bool {
        self.things[id].shield
            || self.always().any(|(source, does)| matches!(does, Do::Shield(who) if self.meant(who, source, id)))
    }

    /// What a creature costs now, in this column.
    pub fn cost(&self, id: Id, column: usize) -> i32 {
        let thing = &self.things[id];
        let side = &self.sides[thing.owner];
        let card = |id: Id| &self.things[id].known.card;
        let mut cost = thing.known.card.cost;
        if thing.known.cheaper.is_some_and(|sort| side.field.iter().flatten().any(|ally| sort.is(card(*ally)))) {
            cost -= 1;
        }
        if let (Some((sort, less)), Some(old)) = (thing.known.chases, side.field[column])
            && sort.is(card(old))
        {
            cost -= less;
        }
        cost.max(0)
    }

    /// How many turns there have been.
    pub fn turn(&self) -> u32 {
        self.turns
    }

    /// Who has to act.
    pub fn next(&self) -> Option<usize> {
        if self.stage == Stage::Over {
            None
        } else if let Some(ask) = &self.ask {
            Some(ask.side)
        } else if let Some(battle) = &self.battle {
            Some(battle.next)
        } else if self.stage == Stage::Hands {
            self.kept.iter().position(|kept| !kept)
        } else {
            Some(self.active)
        }
    }

    /// Whether a side may do this now, or why not.
    pub fn may(&self, side: usize, act: Act) -> Result<(), Refused> {
        let when = |right: bool, why: Refused| if right { Ok(()) } else { Err(why) };
        when(self.stage != Stage::Over, "The duel is over.")?;
        let mine = &self.sides[side];
        if let Some(ask) = &self.ask {
            let Act::Choose(choice) = act else { return Err("First choose a card.") };
            when(ask.side == side, "Your opponent is choosing.")?;
            return match choice {
                Some(id) => when(ask.from.contains(&id), "Choose one of the marked cards."),
                None => when(ask.optional, "You have to choose one."),
            };
        }
        if self.stage == Stage::Hands {
            when(matches!(act, Act::Keep | Act::Redraw), "First keep or change your hand.")?;
            return when(!self.kept[side], "You have your hand.");
        }
        if let Some(battle) = &self.battle {
            when(battle.next == side, "It is your opponent's word.")?;
            if battle.shown {
                return when(act == Act::Settle, "The battle is being decided.");
            }
            return match act {
                Act::Pass => Ok(()),
                Act::Trick(id) => {
                    let known = when(mine.hand.contains(&id), "That card is not in your hand.").map(|()| self.known(id))?;
                    when(known.card.kind == Kind::Trick, "Only tricks can be played in a battle.")?;
                    when(!battle.no_tricks, "No more tricks can be played in this battle.")?;
                    let source = id;
                    let fits = |who: &Who| self.fighter(side).is_some_and(|id| self.meant(who, source, id));
                    when(known.needs.is_empty() || known.needs.iter().any(fits), "This trick does not fit your creature.")?;
                    when(known.card.cost <= battle.stars[side], "You do not have enough stars.")
                }
                Act::Use(id, at) => self.may_use(side, id, at, Some(battle.stars[side])),
                _ => Err("Finish the battle first."),
            };
        }
        when(self.active == side, "It is your opponent's turn.")?;
        match act {
            Act::Go => when(self.stage == Stage::Set, "Your creatures are on their way already."),
            Act::End => Ok(()),
            Act::Place(id) => {
                when(mine.hand.contains(&id), "That card is not in your hand.")?;
                when(self.stage == Stage::Set, "Cards go into the inventory before your creatures act.")?;
                when(!mine.placed, "One card a turn goes into the inventory.")
            }
            Act::Play(id, column) => {
                when(mine.hand.contains(&id) && column < COLUMNS, "That card is not in your hand.")?;
                let card = &self.known(id).card;
                when(card.kind == Kind::Creature, "Only creatures stand in a column.")?;
                when(self.stage == Stage::Set, "Creatures are played before the others act.")?;
                when(self.cost(id, column) <= mine.coins, "You do not have enough coins.")?;
                when(!self.twin(id, column), "This hero is in play already.")
            }
            Act::Use(id, at) => {
                when(self.stage == Stage::Set, "Actions are used before your creatures act.")?;
                self.may_use(side, id, at, None)
            }
            Act::Hunt(column) | Act::Attack(column) => {
                let id = mine.field.get(column).copied().flatten().ok_or("Nobody stands there.")?;
                when(self.is(id, State::Ready), "This creature is zapped. It gets ready in your next turn.")?;
                if matches!(act, Act::Hunt(_)) {
                    return when(self.hunts_past(id), "Somebody stands in the way.");
                }
                when(self.guard(id).is_some(), "Nobody is there to attack.")?;
                when(self.target(id).is_some(), "A card keeps this creature from attacking.")
            }
            _ => Err("Not now."),
        }
    }

    /// Whether this is a Hero who stands already in another column.
    pub(super) fn twin(&self, id: Id, column: usize) -> bool {
        let card = &self.known(id).card;
        let field = &self.sides[self.things[id].owner].field;
        let mut others = field.iter().enumerate().filter(|(at, _)| *at != column).filter_map(|(_, id)| *id);
        card.hero && others.any(|other| self.name(other) == card.title)
    }

    /// `stars`: in a battle, and how many there are.
    fn may_use(&self, side: usize, id: Id, at: usize, stars: Option<i32>) -> Result<(), Refused> {
        let when = |right: bool, why: Refused| if right { Ok(()) } else { Err(why) };
        let thing = self.things.get(id).ok_or("There is no such card.")?;
        when(thing.owner == side && self.in_play().contains(&id), "That card is not in play for you.")?;
        let ability = thing.known.abilities.get(at).ok_or("It has no such action.")?;
        let (costs, count, have) = match (&ability.when, stars) {
            (When::Spend(count, costs), None) => (costs, *count, self.sides[side].coins),
            (When::Stars(count, costs), Some(stars)) => (costs, *count, stars),
            (When::Spend(..), Some(_)) => return Err("This action is for your own turn."),
            _ => return Err("This action is for battles."),
        };
        when(count <= have, if stars.is_some() { "You do not have enough stars." } else { "You do not have enough coins." })?;
        when(self.holds(ability, id), "It needs more scored cards in its column.")?;
        when(ability.only.iter().all(|who| self.there(who, id)), "It has to be in the battle for that.")?;
        for cost in costs {
            match cost {
                Cost::ZapMe => when(self.is(id, State::Ready), "It is zapped.")?,
                Cost::Discard(count) => when(self.sides[side].hand.len() >= *count as usize, "You have no card to discard.")?,
                cost => when(self.choices(cost, id, side).is_none_or(|from| from.len() >= cost.count()), "You have nothing to pay it with.")?,
            }
        }
        let nobody = |does: &Do| {
            let needs = match does {
                Do::PlayFree(_) | Do::BreakClosed | Do::PlayResource | Do::Swap(..) => true,
                // As in the original: a card is zapped only when it is ready, and attacks only with a foe.
                Do::Zap(who) | Do::Attack(who) => who.pick == Pick::Me,
                _ => false,
            };
            needs && !self.matters(does, id, side)
        };
        when(!ability.does.iter().any(nobody), "There is nothing it could do now.")?;
        // To act by itself a creature must be ready, unless being zapped is the price.
        let acts = |does: &Do| matches!(does, Do::Hunt(who) | Do::Attack(who) if who.pick == Pick::Me);
        let zaps = costs.contains(&Cost::ZapMe);
        when(zaps || !ability.does.iter().any(acts) || self.is(id, State::Ready), "It is zapped.")
    }

    /// Everything a side may do now.
    pub fn acts(&self, side: usize) -> Vec<Act> {
        if let Some(ask) = self.ask.as_ref().filter(|ask| ask.side == side) {
            let none = ask.optional.then_some(Act::Choose(None));
            return ask.from.iter().map(|id| Act::Choose(Some(*id))).chain(none).collect();
        }
        let mut acts = vec![Act::Keep, Act::Redraw, Act::Go, Act::Pass, Act::Settle, Act::End];
        for id in &self.sides[side].hand {
            acts.extend([Act::Place(*id), Act::Trick(*id)]);
            acts.extend((0..COLUMNS).map(|column| Act::Play(*id, column)));
        }
        acts.extend((0..COLUMNS).flat_map(|column| [Act::Hunt(column), Act::Attack(column)]));
        for id in self.in_play() {
            acts.extend((0..self.known(id).abilities.len()).map(|at| Act::Use(id, at)));
        }
        acts.retain(|act| self.may(side, *act).is_ok());
        acts
    }

    /// Do it, with everything that follows until somebody has to act again.
    pub fn act(&mut self, side: usize, act: Act) -> Result<(), Refused> {
        self.may(side, act)?;
        match act {
            Act::Keep => self.keep(side),
            Act::Redraw => {
                let hand = std::mem::take(&mut self.sides[side].hand);
                self.sides[side].deck.extend(hand);
                self.shuffle(side);
                self.draw(side, FIRST_HAND);
                self.keep(side);
            }
            Act::Place(id) => {
                self.lay(side, id);
                (self.sides[side].placed, self.sides[side].coins) = (true, self.sides[side].coins + self.worth(side));
            }
            Act::Play(id, column) => {
                self.sides[side].coins -= self.cost(id, column);
                self.enter(id, column, false);
            }
            Act::Use(id, at) => self.use_ability(side, id, at),
            Act::Go => self.stage = Stage::Go,
            Act::Hunt(column) => {
                self.stage = Stage::Go;
                if let Some(id) = self.sides[side].field[column] {
                    self.hunt(id, true);
                }
            }
            Act::Attack(column) => {
                self.stage = Stage::Go;
                if let Some(id) = self.sides[side].field[column] {
                    self.attack(id, true);
                }
            }
            Act::Trick(id) => {
                self.sides[side].hand.retain(|one| *one != id);
                self.sides[side].discard.push(id);
                self.say(side, "play", "plays", self.name(id).to_owned());
                let known = self.known(id).clone();
                if let Some(battle) = &mut self.battle {
                    battle.stars[side] -= known.card.cost;
                    (battle.passed, battle.next) = (0, 1 - side);
                    battle.tricks[side] += 1;
                }
                for ability in known.abilities.iter().filter(|one| one.when == When::Trick) {
                    self.plan(&ability.does, id, side);
                }
                self.happens(Happening::Trick, id);
            }
            Act::Pass => {
                if let Some(battle) = &mut self.battle {
                    (battle.passed, battle.next) = (battle.passed + 1, 1 - side);
                    if battle.passed >= 2 {
                        self.flip();
                    }
                }
            }
            Act::Settle => self.settle(),
            Act::End => self.end(),
            Act::Choose(choice) => {
                if let Some(ask) = self.ask.take() {
                    (self.about, self.stood, self.place) = (ask.job.about, ask.job.stood, ask.job.place);
                    match choice {
                        Some(id) => self.do_to(&ask.job, id),
                        None => self.declined(&ask.job),
                    }
                }
            }
        }
        self.go_on();
        Ok(())
    }

    pub(super) fn say(&mut self, side: usize, you: &str, they: &str, what: String) {
        self.log.push(if side == 0 { format!("You {you} {what}.") } else { format!("Your opponent {they} {what}.") });
    }

    /// A card from the hand into the inventory.
    pub(super) fn lay(&mut self, side: usize, id: Id) {
        self.sides[side].hand.retain(|one| *one != id);
        self.sides[side].inventory.push(id);
        let open = self.known(id).card.kind == Kind::Resource;
        self.things[id].open = open;
        self.say(side, "put", "puts", if open { self.name(id).to_owned() } else { "a card".into() } + " into the inventory");
        if open {
            if self.known(id).card.text.starts_with("When you play me, zap me") {
                self.things[id].zapped = true;
            }
            self.happens(Happening::Played, id);
        }
    }

    /// A creature from the hand or the discard pile into a column.
    pub(super) fn enter(&mut self, id: Id, column: usize, doomed: bool) {
        self.befalls(Fate::Enter(id, column, doomed));
    }

    pub(super) fn entered(&mut self, id: Id, column: usize) {
        let side = self.things[id].owner;
        self.sides[side].hand.retain(|one| *one != id);
        self.sides[side].discard.retain(|one| *one != id);
        self.say(side, "play", "plays", self.name(id).to_owned());
        let old = self.sides[side].field[column];
        if let Some(old) = old {
            // It goes to the discard pile, but "a chased creature is not destroyed", says the game's help.
            self.happens(Happening::Chased, old);
            if Sort::Stacker.is(&self.known(id).card) {
                // (R) With what lay beneath it.
                let mut under = std::mem::take(&mut self.things[old].under);
                self.leave(old, true);
                self.sides[side].discard.retain(|one| *one != old);
                under.push(old);
                self.things[id].under.extend(under);
            } else {
                self.leave(old, true);
            }
        }
        self.sides[side].field[column] = Some(id);
        self.things[id].zapped = self.sleepy(id);
        if let Some(old) = old {
            self.happens_about(Happening::Chases, id, old);
        }
        self.happens(Happening::Played, id);
        self.happens(Happening::Arrives, id);
    }

    fn keep(&mut self, side: usize) {
        self.kept[side] = true;
        if self.kept == [true; 2] {
            self.begin_turn();
        }
    }

    fn begin_turn(&mut self) {
        let side = self.active;
        self.turns += 1;
        if self.turns > MOST_TURNS {
            // (R) The game names no limit and no tie. Nobody wins one here, so it pays nothing.
            let score = [0, 1].map(|side| self.sides[side].score());
            self.tie = score[0] == score[1];
            return self.over(usize::from(score[1] >= score[0]));
        }
        self.stage = Stage::Set;
        self.log.push(if side == 0 { "Your turn." } else { "Your opponent's turn." }.into());
        // Whoever begins the match has only the first hand.
        if self.turns > 1 {
            self.draw(side, DRAWS);
        }
        let mine: Vec<Id> = self.creatures(side).chain(self.sides[side].inventory.iter().copied()).collect();
        let (asleep, one_of) = self.kept_zapped(side);
        if let Some(first) = one_of.first() {
            self.plan(&[Do::ReadyOne(one_of.clone())], *first, side);
        }
        for id in mine {
            if asleep.contains(&id) || one_of.contains(&id) {
                continue;
            }
            let was = (self.things[id].zapped, self.things[id].stunned);
            (self.things[id].zapped, self.things[id].stunned) = (was.1, false);
            if was == (true, false) {
                self.things[id].lent.clear();
                self.happens(Happening::Readied, id);
            }
        }
        (self.sides[side].placed, self.sides[side].coins) = (false, self.sides[side].inventory.len() as i32 * self.worth(side));
    }

    /// (R) The turn ends with no more than so many cards in hand. In the original's games more than that are kept
    /// while the turn lasts, and none was seen to end with more.
    fn end(&mut self) {
        let side = self.active;
        let many = self.sides[side].hand.len().saturating_sub(MOST_IN_HAND);
        match self.sides[side].hand.first().copied().filter(|_| many > 0) {
            Some(source) => {
                self.ending = true;
                self.plan(&[Do::Discard(many as i32)], source, side);
            }
            None => self.end_turn(),
        }
    }

    fn end_turn(&mut self) {
        for id in std::mem::take(&mut self.doomed) {
            self.destroy(id);
        }
        for thing in &mut self.things {
            thing.turn = (0, 0);
        }
        self.active = 1 - self.active;
        self.begin_turn();
    }

    fn over(&mut self, winner: usize) {
        (self.stage, self.winner) = (Stage::Over, Some(winner));
        self.clear_flips();
        (self.ask, self.battle) = (None, None);
        self.jobs.clear();
    }

    /// The flipped cards go to the discard piles.
    pub(super) fn clear_flips(&mut self) {
        let Some(battle) = &mut self.battle else { return };
        for (side, cards) in std::mem::take(&mut battle.flipped).into_iter().enumerate() {
            self.sides[side].discard.extend(cards);
        }
    }

    /// Give up.
    pub fn yield_to(&mut self, winner: usize) {
        self.over(winner);
    }

    fn use_ability(&mut self, side: usize, id: Id, at: usize) {
        let known = self.known(id).clone();
        let Some(ability) = known.abilities.get(at) else { return };
        let costs = match &ability.when {
            When::Spend(count, costs) => {
                self.sides[side].coins -= count;
                costs
            }
            When::Stars(count, costs) => {
                if let Some(battle) = &mut self.battle {
                    battle.stars[side] -= count;
                    (battle.passed, battle.next) = (0, 1 - side);
                }
                costs
            }
            _ => return,
        };
        self.say(side, "use", "uses", known.card.title.clone());
        let mut chosen = Vec::new();
        for cost in costs {
            match cost {
                Cost::ZapMe => self.things[id].zapped = true,
                Cost::TurnMe => self.things[id].open = false,
                Cost::Discard(count) => self.plan(&[Do::Discard(*count)], id, side),
                Cost::DestroyMe => self.give_up(id),
                // Only "if you do" asks for it: `effects.rs`.
                Cost::Coins(_) => {}
                cost => chosen.push(*cost),
            }
        }
        if chosen.is_empty() {
            self.plan(&ability.does, id, side);
        } else {
            self.plan(&[Do::Price(chosen, ability.does.clone())], id, side);
        }
    }

    pub(super) fn plan(&mut self, does: &[Do], source: Id, side: usize) {
        self.plan_about(does, source, side, None);
    }

    fn plan_about(&mut self, does: &[Do], source: Id, side: usize, about: Option<Id>) {
        let (stood, place) = (self.column(source), about.and_then(|id| self.column(id)));
        let job = |does: &Do| Job { does: does.clone(), source, side, about, stood, place, done: Vec::new() };
        self.jobs.extend(does.iter().map(job));
    }

    /// Set off what waits for this to happen to a card.
    fn happens(&mut self, what: Happening, to: Id) {
        self.happens_about(what, to, to);
    }

    fn happens_about(&mut self, what: Happening, to: Id, about: Id) {
        // What only counts for the one it is about is looked at now.
        let before = self.about.replace(about);
        // "One of your creatures" is none of the inventory. Only tricks and scored cards are meant from beside the field.
        let creature = matches!(what, Happening::Trick | Happening::Scored) || self.column(to).is_some();
        for source in self.in_play() {
            let known = self.known(source).clone();
            for ability in &known.abilities {
                if let When::Event(happening, who) = &ability.when
                    && *happening == what
                    && (creature || who.pick == Pick::Me)
                    && (self.meant(who, source, to) || (who.pick == Pick::Me && source == to && who.attacking.is_none()))
                    && self.holds(ability, source)
                    && (ability.margin == 0 || self.last.is_some_and(|last| last.margin >= ability.margin))
                    && ability.only.iter().all(|who| self.there(who, source))
                {
                    self.plan_about(&ability.does, source, self.things[source].owner, Some(about));
                }
            }
        }
        self.about = before;
    }

    /// Destroyed as a price, whatever protects it.
    pub(super) fn give_up(&mut self, id: Id) {
        self.happens(Happening::Destroyed, id);
        self.leave(id, true);
    }

    /// Out of play: into the discard pile, or back into the hand.
    pub(super) fn leave(&mut self, id: Id, discarded: bool) {
        let owner = self.things[id].owner;
        let side = &mut self.sides[owner];
        side.field.iter_mut().filter(|one| **one == Some(id)).for_each(|one| *one = None);
        side.inventory.retain(|one| *one != id);
        if discarded { side.discard.push(id) } else { side.hand.push(id) }
        side.discard.append(&mut self.things[id].under);
        let thing = &mut self.things[id];
        (thing.zapped, thing.stunned, thing.open, thing.shield) = (false, false, false, false);
        (thing.turn, thing.battle) = ((0, 0), (0, 0));
        thing.lent.clear();
        self.doomed.retain(|one| *one != id);
        self.things.iter_mut().for_each(|thing| thing.lent.retain(|(to, _)| *to != Some(id)));
    }

    pub(super) fn destroy(&mut self, id: Id) {
        if self.column(id).is_some() && !self.shielded(id) {
            self.befalls(Fate::Destroyed(id));
        } else if self.sides[self.things[id].owner].inventory.contains(&id) {
            self.give_up(id);
        }
    }

    pub(super) fn destroyed(&mut self, id: Id) {
        if self.column(id).is_some() {
            self.log.push(format!("{} is destroyed.", self.name(id)));
            self.give_up(id);
        }
    }

    pub(super) fn stunned(&mut self, id: Id) {
        (self.things[id].zapped, self.things[id].stunned) = (true, true);
        self.log.push(format!("{} is stunned.", self.name(id)));
    }

    pub(super) fn score(&mut self, side: usize, column: usize, count: i32) {
        if self.battle.as_ref().is_some_and(|battle| battle.nobody_scores) {
            return;
        }
        for _ in 0..count {
            let Some(card) = self.top(side) else { break };
            self.sides[side].piles[column].push(card);
            self.happens(Happening::Scored, card);
        }
        self.say(side, "score", "scores", if count == 1 { "a card".into() } else { format!("{count} cards") });
        self.enough(side);
    }

    /// A creature leaves the field for the pile of its column.
    pub(super) fn score_it(&mut self, id: Id) {
        let Some(column) = self.column(id).filter(|_| self.battle.as_ref().is_none_or(|battle| !battle.nobody_scores)) else { return };
        let side = self.things[id].owner;
        self.leave(id, true);
        self.sides[side].discard.retain(|one| *one != id);
        self.sides[side].piles[column].push(id);
        self.say(side, "score", "scores", self.name(id).to_owned());
        self.happens(Happening::Scored, id);
        self.enough(side);
    }

    fn enough(&mut self, side: usize) {
        if self.sides[side].score() >= GOAL {
            self.over(side);
        }
    }

    /// Its turn's hunt zaps a creature; what a card lets it do beyond that does not.
    fn hunt(&mut self, id: Id, zaps: bool) {
        let Some(column) = self.column(id) else { return };
        let owner = self.things[id].owner;
        self.things[id].zapped |= zaps;
        self.say(owner, "hunt", "hunts", format!("with {}", self.name(id)));
        self.happens(Happening::Hunts, id);
        if !self.barren(id) {
            self.score(owner, column, 1);
        }
    }

    pub(super) fn attack(&mut self, attacker: Id, zaps: bool) {
        if self.battle.is_none() {
            self.befalls(Fate::Attack(attacker, zaps));
        }
    }

    pub(super) fn start(&mut self, attacker: Id, zaps: bool) {
        let (Some(column), Some(defender), None) = (self.column(attacker), self.target(attacker), &self.battle) else { return };
        let side = self.things[attacker].owner;
        self.things[attacker].zapped |= zaps;
        self.log.push(format!("{} attacks {}.", self.name(attacker), self.name(defender)));
        let stars = [0, 1].map(|side| self.sides[side].inventory.len() as i32 * self.worth(side));
        self.battle = Some(Battle {
            column,
            attacker,
            defender,
            stars,
            // (R) The attacker has the first word.
            next: side,
            passed: 0,
            extra: [0; 2],
            flipped: Default::default(),
            gems: [[0; 4]; 2],
            shown: false,
            no_tricks: false,
            nobody_dies: false,
            nobody_scores: false,
            red: [false; 2],
            many: Vec::new(),
            even: Vec::new(),
            wins: Vec::new(),
            prizes: Vec::new(),
            then: Vec::new(),
            after: Vec::new(),
            tricks: [0; 2],
            growing: Vec::new(),
        });
        self.happens(Happening::Attacks, attacker);
        self.happens(Happening::Attacked, defender);
    }

    /// Both have passed: flip, count the gems and set off the power-ups.
    fn flip(&mut self) {
        let Some(fighters) = self.battle.as_ref().map(|b| [b.attacker, b.defender]) else { return };
        for id in fighters {
            let side = self.things[id].owner;
            for _ in 0..self.flips(id) {
                let Some(card) = self.top(side) else { break };
                let mut gems = self.known(card).card.gems;
                if let Some(battle) = &mut self.battle {
                    if battle.red[side] {
                        gems = [0, gems.iter().sum(), 0, 0];
                    }
                    battle.flipped[side].push(card);
                    battle.gems[side].iter_mut().zip(gems).for_each(|(sum, gem)| *sum += gem);
                }
            }
        }
        let Some((gems, many)) = self.battle.as_mut().map(|battle| {
            (battle.shown, battle.next) = (true, 0);
            (battle.gems, battle.many.clone())
        }) else {
            return;
        };
        for id in fighters {
            let side = self.things[id].owner;
            let sum: i32 = gems[side].iter().sum();
            // (R) The gems go to what counts.
            let attacks = id == fighters[0] || self.known(fighters[0]).trickster;
            let bonus = &mut self.things[id].battle;
            if attacks { bonus.0 += sum } else { bonus.1 += sum }
            let known = self.known(id).clone();
            for ability in &known.abilities {
                let set_off = match &ability.when {
                    When::Gems(_) if self.mute(id) => false,
                    When::Gems(needed) => needed.iter().zip(gems[side]).all(|(needed, have)| *needed <= have),
                    When::Many(most) => sum > *most,
                    _ => false,
                };
                if set_off && self.holds(ability, id) {
                    let shine = matches!(ability.when, When::Gems(_)).then_some(Do::Shine);
                    self.plan(&[Do::PowerUp(shine.into_iter().chain(ability.does.clone()).collect())], id, side);
                }
            }
            for (source, least, does) in &many {
                if self.things[*source].owner == side && sum >= *least {
                    self.plan(does, *source, side);
                }
            }
        }
    }

    /// Who is left standing scores.
    fn settle(&mut self) {
        self.clear_flips();
        let Some(battle) = self.battle.clone() else { return };
        let standing = [battle.attacker, battle.defender].map(|id| self.column(id).is_some());
        let (attack, defense) = (self.power(battle.attacker).0, self.resists(battle.attacker, battle.defender));
        let winner = match standing {
            [true, true] if attack == defense => None,
            [true, true] => Some(if attack > defense { battle.attacker } else { battle.defender }),
            [true, false] => Some(battle.attacker),
            [false, true] => Some(battle.defender),
            [false, false] => None,
        };
        // (R) With one of them gone there are no numbers to win by.
        let margin = if standing == [true; 2] { (attack - defense).abs() } else { 0 };
        self.last = Some(Fight { margin, ..battle.fight() });
        if let Some(id) = winner {
            self.log.push(format!("{} wins the battle.", self.name(id)));
            let side = self.things[id].owner;
            for (source, least, does) in &battle.wins {
                if self.things[*source].owner == side && margin >= *least {
                    self.plan(does, *source, side);
                }
            }
            for (source, does) in &battle.prizes {
                self.plan(does, *source, side);
            }
            self.happens(Happening::Won, id);
        }
        if !battle.nobody_dies {
            for id in [battle.attacker, battle.defender] {
                if winner != Some(id) && !(winner.is_none() && self.even(id)) {
                    self.destroy(id);
                }
            }
        }
        // What the win sets off comes before the card for it, as cards drawn for it show.
        if winner == Some(battle.attacker) && !battle.nobody_scores {
            self.plan(&[Do::Point(battle.column)], battle.attacker, self.things[battle.attacker].owner);
        }
        self.part(&battle);
    }

    /// The battle is over, whatever came of it. What it set off still knows it by [`Self::last`].
    pub(super) fn part(&mut self, battle: &Battle) {
        for (source, does) in &battle.then {
            self.plan(does, *source, self.things[*source].owner);
        }
        for id in &battle.after {
            self.things[*id].open = false;
        }
        for thing in &mut self.things {
            (thing.battle, thing.shield) = ((0, 0), false);
        }
        self.battle = None;
    }

    /// Everything that is planned, until somebody has to choose.
    pub(super) fn go_on(&mut self) {
        // Enough to read back over a long turn; the opponent's thinking copies all of this.
        const LINES: usize = 60;
        let old = self.log.len().saturating_sub(LINES);
        self.log.drain(..old);
        let mut left = MOST_JOBS;
        while self.ask.is_none() && self.stage != Stage::Over {
            let Some(job) = self.jobs.pop_front() else {
                if std::mem::take(&mut self.ending) {
                    self.end_turn();
                    continue;
                }
                break;
            };
            left -= 1;
            if left == 0 {
                self.jobs.clear();
                break;
            }
            (self.about, self.stood, self.place) = (job.about, job.stood, job.place);
            self.run(job);
        }
        if self.ask.is_none() {
            (self.last, self.about, self.stood, self.place) = (None, None, None, None);
        }
        // Without both of them there is nothing to play tricks for.
        if self.ask.is_none()
            && let Some(battle) = &mut self.battle
            && !battle.shown
        {
            let fighters = [battle.attacker, battle.defender];
            if fighters.iter().any(|id| self.column(*id).is_none())
                && let Some(battle) = &mut self.battle
            {
                (battle.shown, battle.next) = (true, 0);
            }
        }
    }

    fn run(&mut self, job: Job) {
        let (source, side) = (job.source, job.side);
        let who = match &job.does {
            Do::Buff { who, .. }
            | Do::Stun(who)
            | Do::Ready(who)
            | Do::Zap(who)
            | Do::Destroy(who)
            | Do::Return(who)
            | Do::Shield(who)
            | Do::Hunt(who)
            | Do::Attack(who)
            | Do::Move(who)
            | Do::FoeOf(who)
            | Do::ScoreIt(who)
            | Do::Strike(who) => Some(*who),
            Do::Lend(who, _) if who.pick == Pick::That => Some(*who),
            _ => None,
        };
        if let Some(who) = who {
            let meant = self.fitting(&job.does, &who, source);
            if who.pick == Pick::One && meant.len() > 1 {
                let what = question(&job.does);
                self.ask = Some(Ask { side, from: meant, what: what.into(), optional: false, job });
            } else {
                meant.into_iter().for_each(|id| self.do_to(&job, id));
            }
            return;
        }
        let column = self.where_to_score(source, side);
        match &job.does {
            // (R) More than any card gives; an empty deck ends it sooner.
            Do::Draw(count) => self.draw(side, (*count).clamp(0, 100) as usize),
            Do::Coins(count) => self.sides[side].coins += count,
            Do::Score(count) => self.score(side, column, *count),
            Do::Point(column) => self.score(side, *column, 1),
            Do::Discard(count) if *count > 0 => {
                let from = self.sides[side].hand.clone();
                if !from.is_empty() {
                    let what = match self.ending {
                        true => format!("You may keep {MOST_IN_HAND} cards. Which one do you discard?").into(),
                        false => "Which card do you discard?".into(),
                    };
                    self.ask = Some(Ask { side, from, what, optional: false, job });
                }
            }
            Do::Trade(count, _) if *count > 0 => {
                let from = self.sides[side].hand.clone();
                if !from.is_empty() {
                    self.ask = Some(Ask { side, from, what: "Discard a card for this?".into(), optional: true, job });
                }
            }
            Do::Fetch(kind, cost) => {
                let fits = |id: &Id| {
                    let card = &self.things[*id].known.card;
                    kind.is_none_or(|kind| card.kind == kind) && cost.is_none_or(|(from, to)| (from..=to).contains(&card.cost))
                };
                let from: Vec<Id> = self.sides[side].discard.iter().copied().filter(fits).filter(|id| *id != source).collect();
                if !from.is_empty() {
                    self.ask = Some(Ask { side, from, what: "Which card do you take back?".into(), optional: true, job });
                }
            }
            // "If you have more than one empty space, you can choose which one it moves to", says the game's
            // help. (R) If a card of the other side moves it, that side chooses.
            Do::MoveTo(id) => match self.free(*id)[..] {
                [] => {}
                [only] => self.do_to(&job, only),
                _ => self.ask = Some(Ask { side, from: self.free(*id), what: "Where does it move?".into(), optional: false, job }),
            },
            Do::TurnResource => {
                let from: Vec<Id> = self.sides[1 - side].inventory.iter().copied().filter(|id| self.things[*id].open).collect();
                match from[..] {
                    [] => {}
                    [only] => self.do_to(&job, only),
                    _ => self.ask = Some(Ask { side, from, what: "Which resource is turned over?".into(), optional: false, job }),
                }
            }
            Do::Rob(count) if *count > 0 => {
                let from: Vec<Id> =
                    (0..COLUMNS).filter(|at| !self.sides[1 - side].piles[*at].is_empty()).map(|at| pile(1 - side, at)).collect();
                match from[..] {
                    [] => {}
                    [only] => self.do_to(&job, only),
                    _ => self.ask = Some(Ask { side, from, what: "From which pile is a scored card destroyed?".into(), optional: false, job }),
                }
            }
            Do::TurnMe => self.things[source].open = false,
            Do::FoeAttacks => {
                if let Some(foe) = self.foe(source).filter(|_| self.can_be_attacked(source)) {
                    self.attack(foe, false);
                }
            }
            Do::IfFighter(sort, does) => {
                if self.fighter(side).is_some_and(|id| sort.is(&self.known(id).card)) {
                    self.first(does, &job);
                }
            }
            Do::IfAttacking(attacking, does) => {
                let battle = self.battle.as_ref();
                let me = battle.map(|battle| if *attacking { battle.attacker } else { battle.defender });
                if me.is_some_and(|id| self.things[id].owner == side) {
                    self.first(does, &job);
                }
            }
            // The attacker's come first: a creature they destroy has none any more.
            Do::PowerUp(does) => {
                if self.column(source).is_some() {
                    self.first(does, &job);
                }
            }
            Do::Shine => self.log.push(format!("{} uses its power-up.", self.name(source))),
            does if self.battle.is_none() || !matches!(does, Do::Flip(..) | Do::NobodyDies | Do::NobodyScores | Do::NoTricks | Do::TurnMeAfter | Do::IfWins(_)) => {
                self.rare(&job);
            }
            does => {
                let Some(battle) = &mut self.battle else { return };
                match does {
                    Do::Flip(mine, theirs) => {
                        battle.extra[side] += mine;
                        battle.extra[1 - side] += theirs;
                    }
                    Do::NobodyDies => battle.nobody_dies = true,
                    Do::NobodyScores => battle.nobody_scores = true,
                    Do::NoTricks => battle.no_tricks = true,
                    Do::TurnMeAfter => battle.after.push(source),
                    Do::IfWins(does) => battle.wins.push((source, 0, does.clone())),
                    _ => {}
                }
            }
        }
    }

    /// The pile a scored card goes to: the card's own column, that of the battle, or the first with a
    /// creature.
    pub(super) fn where_to_score(&self, source: Id, side: usize) -> usize {
        let field = &self.sides[side].field;
        let about = self.about.filter(|id| self.things[*id].owner == side);
        self.column(source)
            .or(about.and_then(|id| self.column(id)))
            .or(self.stood)
            .or(self.fight().map(|fight| fight.column))
            .or_else(|| field.iter().position(Option::is_some))
            .unwrap_or(0)
    }

    /// The empty places of its side.
    pub(super) fn free(&self, id: Id) -> Vec<Id> {
        let field = &self.sides[self.things[id].owner].field;
        if self.column(id).is_none() { Vec::new() } else { (0..COLUMNS).filter(|at| field[*at].is_none()).collect() }
    }

    pub(super) fn do_to(&mut self, job: &Job, id: Id) {
        match &job.does {
            Do::Buff { attack, defense, per: Per::Tricks { after }, .. } if self.battle.is_some() => {
                if let Some(battle) = &mut self.battle {
                    // (R) "Each trick you play" counts those before this card too; another says "after me".
                    let from = if *after { battle.tricks[job.side] } else { 0 };
                    battle.growing.push((id, (*attack, *defense), from));
                }
            }
            Do::Buff { attack, defense, per, better, turn, .. } => {
                let (a, d) = self.amount(id, (*attack, *defense), better);
                let times = self.per(*per, id, job.source);
                let bonus = if *turn { &mut self.things[id].turn } else { &mut self.things[id].battle };
                bonus.0 += a * times;
                bonus.1 += d * times;
            }
            Do::Stun(_) => self.stun(id),
            Do::Ready(_) => {
                // A stunned one is only zapped after that, as in the ready phase.
                (self.things[id].zapped, self.things[id].stunned) = (self.things[id].stunned, false);
                if !self.things[id].zapped {
                    self.things[id].lent.clear();
                    self.happens(Happening::Readied, id);
                }
            }
            Do::Zap(_) => self.things[id].zapped = true,
            Do::Destroy(_) => self.destroy(id),
            Do::Return(_) => {
                if self.column(id).is_some() || self.sides[self.things[id].owner].inventory.contains(&id) {
                    self.leave(id, false);
                } else {
                    // A played trick or a creature that was destroyed takes itself back.
                    let side = &mut self.sides[self.things[id].owner];
                    if let Some(at) = side.discard.iter().position(|one| *one == id) {
                        side.hand.push(side.discard.remove(at));
                    }
                }
            }
            Do::Shield(_) => self.things[id].shield = true,
            // The texts that are read all say "without zapping".
            Do::Hunt(_) => self.hunt(id, false),
            Do::Attack(_) => self.attack(id, false),
            Do::Move(_) => {
                self.jobs.push_front(Job { does: Do::MoveTo(id), ..job.clone() });
            }
            Do::MoveTo(who) => {
                if let Some(from) = self.column(*who) {
                    let field = &mut self.sides[self.things[*who].owner].field;
                    (field[from], field[id]) = (None, Some(*who));
                }
            }
            Do::Discard(count) => {
                self.sides[job.side].hand.retain(|one| *one != id);
                self.sides[job.side].discard.push(id);
                self.jobs.push_front(Job { does: Do::Discard(count - 1), ..job.clone() });
            }
            Do::Trade(count, does) => {
                self.sides[job.side].hand.retain(|one| *one != id);
                self.sides[job.side].discard.push(id);
                self.jobs.push_front(Job { does: Do::Trade(count - 1, does.clone()), ..job.clone() });
                self.jobs.push_front(Job { does: (**does).clone(), ..job.clone() });
            }
            Do::Fetch(..) => {
                self.sides[job.side].discard.retain(|one| *one != id);
                self.sides[job.side].hand.push(id);
            }
            Do::Rob(count) => {
                self.rob(job.side, id % COLUMNS);
                self.jobs.push_front(Job { does: Do::Rob(count - 1), ..job.clone() });
            }
            Do::TurnResource => self.things[id].open = false,
            _ => self.rare_to(job, id),
        }
    }
}

/// What a side is asked when it has to choose for this.
pub(super) fn question(does: &Do) -> &'static str {
    match does {
        Do::Buff { .. } => "Who gets stronger?",
        Do::Stun(_) => "Who is stunned?",
        Do::Ready(_) => "Who gets ready?",
        Do::Zap(_) => "Who is zapped?",
        Do::Destroy(_) => "Who is destroyed?",
        Do::Return(_) => "Who goes back to the hand?",
        Do::Hunt(_) => "Who hunts?",
        Do::Attack(_) => "Who attacks?",
        Do::Move(_) => "Who moves?",
        Do::Choose(_, does) if matches!(does[..], [Do::Ready(_), ..]) => "Who gets ready?",
        Do::Choose(..) => "Whose strength is added?",
        Do::ChooseResource(_) => "Which resource?",
        Do::ScoreIt(_) => "Who is scored?",
        Do::FoeOf(_) => "Whose foe attacks?",
        Do::Strike(_) => "Who is zapped, to destroy its foe?",
        _ => "Which creature?",
    }
}

#[cfg(test)]
mod tests {
    use super::{super::words::tests::card, *};

    /// Both decks are forty of one creature.
    fn duel(mine: Known, theirs: Known) -> Duel {
        let deck = |known: Known| vec![Arc::new(known); 40];
        let mut duel = Duel::new([deck(mine), deck(theirs)], 0, 7);
        duel.act(0, Act::Keep).unwrap();
        duel.act(1, Act::Keep).unwrap();
        duel
    }

    fn creature(power: [i32; 3], gems: [i32; 4], text: &str) -> Known {
        card(1, Kind::Creature, power, gems, text)
    }

    /// Put the first card of a hand into a column without paying.
    fn stand(duel: &mut Duel, side: usize, column: usize) -> Id {
        let id = duel.sides[side].hand.remove(0);
        duel.sides[side].field[column] = Some(id);
        id
    }

    fn fight(duel: &mut Duel) {
        for _ in 0..2 {
            let next = duel.next().unwrap();
            duel.act(next, Act::Pass).unwrap();
        }
        duel.act(0, Act::Settle).unwrap();
    }

    #[test]
    fn a_turn_draws_places_plays_and_hunts() {
        let mut duel = duel(creature([1, 2, 2], [0; 4], ""), creature([1, 2, 2], [0; 4], ""));
        assert_eq!((duel.sides[0].hand.len(), duel.stage, duel.next()), (6, Stage::Set, Some(0)));
        let [a, b] = [duel.sides[0].hand[0], duel.sides[0].hand[1]];
        assert!(duel.act(0, Act::Play(a, 0)).is_err(), "no coins yet");
        duel.act(0, Act::Place(a)).unwrap();
        assert!(duel.act(0, Act::Place(b)).is_err(), "one a turn");
        assert!(!duel.things[a].open);
        duel.act(0, Act::Play(b, 1)).unwrap();
        assert_eq!(duel.sides[0].coins, 0);
        duel.act(0, Act::Hunt(1)).unwrap();
        assert_eq!((duel.sides[0].piles[1].len(), duel.things[b].zapped, duel.stage), (1, true, Stage::Go));
        assert!(duel.act(0, Act::Hunt(1)).is_err());
        duel.act(0, Act::End).unwrap();
        assert_eq!(duel.next(), Some(1));
        duel.act(1, Act::End).unwrap();
        assert!(!duel.things[b].zapped, "ready again");
        assert_eq!((duel.sides[0].coins, duel.sides[0].hand.len()), (1, 6));
    }

    #[test]
    fn a_hunt_without_zapping_leaves_the_turns_own_hunt() {
        let text = "[Spend 1] >> I hunt without zapping. I can't do this unless I'm ready.";
        let mut duel = duel(creature([1, 2, 2], [0; 4], text), creature([1, 2, 2], [0; 4], ""));
        let id = stand(&mut duel, 0, 0);
        duel.sides[0].coins = 1;
        duel.act(0, Act::Use(id, 0)).unwrap();
        assert_eq!((duel.sides[0].score(), duel.things[id].zapped), (1, false));
        duel.act(0, Act::Hunt(0)).unwrap();
        assert_eq!((duel.sides[0].score(), duel.things[id].zapped), (2, true));
        // The same for an attack: the winner may still attack once more.
        let text = "When you play me, one of your ready creatures attacks without zapping.";
        let mut duel = self::duel(creature([0, 9, 9], [0; 4], text), creature([1, 0, 1], [0; 4], ""));
        stand(&mut duel, 1, 0);
        let id = duel.sides[0].hand[0];
        duel.act(0, Act::Play(id, 0)).unwrap();
        fight(&mut duel);
        assert_eq!((duel.sides[0].score(), duel.things[id].zapped), (1, false));
    }

    #[test]
    fn a_tie_at_the_last_turn_is_nobodys_win() {
        for (scored, tie, winner) in [([0, 0], true, 1), ([1, 0], false, 0), ([0, 1], false, 1)] {
            let mut duel = duel(creature([9, 1, 1], [0; 4], ""), creature([9, 1, 1], [0; 4], ""));
            for (side, count) in scored.into_iter().enumerate() {
                for _ in 0..count {
                    let id = duel.sides[side].deck.pop().unwrap();
                    duel.sides[side].piles[0].push(id);
                }
            }
            duel.turns = MOST_TURNS;
            duel.act(0, Act::End).unwrap();
            assert_eq!((duel.tie, duel.winner), (tie, Some(winner)));
        }
    }

    #[test]
    fn a_battle_is_won_lost_or_a_tie_and_gems_count() {
        // Attack 3 and two gems against defense 4, then 5, then 6.
        for (defense, standing, score) in [(4, [true, false], 1), (5, [false, false], 0), (6, [false, true], 0)] {
            let mut duel = duel(creature([1, 3, 1], [0, 1, 1, 0], ""), creature([1, 0, defense], [0; 4], ""));
            let (a, b) = (stand(&mut duel, 0, 2), stand(&mut duel, 1, 2));
            assert!(duel.act(0, Act::Hunt(2)).is_err(), "somebody is in the way");
            duel.act(0, Act::Attack(2)).unwrap();
            fight(&mut duel);
            assert_eq!([a, b].map(|id| duel.column(id).is_some()), standing, "defense {defense}");
            assert_eq!((duel.sides[0].score(), duel.sides[1].score()), (score, 0));
            assert!(duel.battle.is_none());
        }
    }

    #[test]
    fn a_power_up_needs_its_gems_and_a_choice_waits() {
        let text = "[RG]: Stun all your opponent's creatures.\n[YY]: Score a card.";
        let mut duel = duel(creature([1, 9, 1], [0, 1, 1, 0], text), creature([1, 1, 1], [0; 4], ""));
        let others = [stand(&mut duel, 1, 0), stand(&mut duel, 1, 1)];
        stand(&mut duel, 0, 0);
        duel.act(0, Act::Attack(0)).unwrap();
        fight(&mut duel);
        assert!(duel.things[others[1]].stunned && duel.sides[0].score() == 1);
        // Two to choose from: the game waits, and takes no other card.
        let text = "When you play me, stun an opponent's creature.";
        let mut duel = self::duel(creature([0, 1, 1], [0; 4], text), creature([1, 1, 1], [0; 4], ""));
        let others = [stand(&mut duel, 1, 0), stand(&mut duel, 1, 1)];
        let card = duel.sides[0].hand[0];
        duel.act(0, Act::Play(card, 2)).unwrap();
        assert!(duel.act(0, Act::End).is_err() && duel.act(0, Act::Choose(Some(card))).is_err());
        duel.act(0, Act::Choose(Some(others[1]))).unwrap();
        assert_eq!(others.map(|id| duel.things[id].stunned), [false, true]);
        duel.act(0, Act::End).unwrap();
        assert!(duel.things[others[1]].zapped && !duel.things[others[1]].stunned, "zapped for a turn more");
        // Not the one opposite, only who is weak enough, and one for each card given away.
        let text = "When you play me, stun one of my foe's allies.\n\
            [Spend 0], Zap me >> Destroy an opponent's creature with defense equal to or less than my attack.\n\
            [Spend 0], discard up to three cards >> Stun that many opponent's creatures.";
        let mut duel = self::duel(creature([0, 1, 1], [0; 4], text), creature([1, 1, 1], [0; 4], ""));
        let others = [stand(&mut duel, 1, 0), stand(&mut duel, 1, 1)];
        duel.things[others[1]].turn.1 = 5;
        let card = duel.sides[0].hand[0];
        duel.act(0, Act::Play(card, 0)).unwrap();
        assert_eq!(others.map(|id| duel.things[id].stunned), [false, true]);
        duel.act(0, Act::Use(card, 2)).unwrap();
        let given = duel.sides[0].hand[0];
        duel.act(0, Act::Choose(Some(given))).unwrap();
        duel.act(0, Act::Choose(Some(others[0]))).unwrap();
        duel.act(0, Act::Choose(None)).unwrap();
        assert!(duel.things[others[0]].stunned && duel.next() == Some(0));
        duel.act(0, Act::Use(card, 1)).unwrap();
        assert_eq!(others.map(|id| duel.column(id)), [None, Some(1)]);
    }

    #[test]
    fn tricks_cost_stars_and_twelve_scored_cards_win() {
        let mut duel = duel(creature([1, 1, 1], [0; 4], ""), creature([1, 1, 3], [0; 4], ""));
        let trick = duel.things.len();
        let known = Arc::new(card(9, Kind::Trick, [1, 0, 0], [0; 4], "Your attacking creature gets +3 attack."));
        duel.things.push(Thing { known, ..duel.things[0].clone() });
        duel.sides[0].hand.push(trick);
        stand(&mut duel, 0, 0);
        stand(&mut duel, 1, 0);
        for column in 0..3 {
            for _ in 0..if column == 0 { 3 } else { 4 } {
                let id = duel.sides[0].deck.pop().unwrap();
                duel.sides[0].piles[column].push(id);
            }
        }
        duel.act(0, Act::Attack(0)).unwrap();
        assert!(duel.act(0, Act::Trick(trick)).is_err(), "no stars");
        duel.battle.as_mut().unwrap().stars[0] = 1;
        duel.act(0, Act::Trick(trick)).unwrap();
        assert_eq!(duel.next(), Some(1), "the other side answers");
        fight(&mut duel);
        assert_eq!((duel.winner, duel.stage, duel.next()), (Some(0), Stage::Over, None));
        assert!(duel.acts(0).is_empty() && duel.act(0, Act::End).is_err());
    }
}
