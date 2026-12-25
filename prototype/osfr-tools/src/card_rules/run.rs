//! Playing the scripts: a turn, the cards and abilities in it, hunting, battle and points.
//!
//! The rules pause for the players. Rather than keep a half-played rule alive, a turn is a plain
//! function of the table at its start and of what the players chose since: it runs until it needs
//! a choice that is not there yet, and runs again from the start with that choice added. What it
//! says is the same up to there, so only the rest is new.
//!
//! The order of steps and events is the client's (`103f66f0` a play, `104e7aa0` an event,
//! `10432540` a battle, `104a0480` a hunt) and was held against whole games of the original.
use super::{
    script::{Map, Math, Node, Op, Value},
    table::Dice,
    world::{CANNOT_BE_READIED, CANNOT_BE_STUNNED, CHASE_CANCELLED, Env, Event, Grant, Modifier,
        NO_EVENT, READY, STUNNED, World, at, kind, prop, setting},
};
use crate::card_match::wire::{self, Place};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

/// The states of the client's copy that wait for the server, or for the other player.
pub const DRAWING: i32 = 90_025;
pub const CHOOSING: i32 = 258;
pub const PLAYING: i32 = 247;
pub const HUNTING: i32 = 90_033;
const PICKING: i32 = 250;
const ANSWERING: i32 = 90_023;
pub const SCORING: i32 = 90_028;

/// The parts of a turn and the rules that play them (`10488b80`).
pub const TURN: [(i32, i32); 3] = [(90_065, 1_000_113), (90_066, 1_000_114), (90_067, 1_000_115)];

/// The two buttons of a bubble; a bubble with one has the first.
pub const FIRST_BUTTON: i32 = 1;
pub const SECOND_BUTTON: i32 = 2;

/// Keys of an action.
pub mod key {
    /// 1 for a card that is played, 4 for an ability.
    pub const SORT: i32 = 1;
    pub const USES: i32 = 2;
    /// 2 if what it adds is worked out anew each time.
    pub const CHANGING: i32 = 4;
    pub const AUTOMATIC: i32 = 5;
    pub const COST_RULE: i32 = 6;
    pub const DURATION: i32 = 10;
    pub const EFFECT: i32 = 12;
    pub const EVENT: i32 = 15;
    pub const PART: i32 = 18;
    pub const CONDITION: i32 = 20;
    pub const GROUP: i32 = 25;
    pub const PRICE: i32 = 90_056;
}
/// The group of the actions that put a card into the inventory.
pub const TO_INVENTORY: i32 = 15_243;

/// What the engine itself tells the scripts of.
pub mod event {
    /// Not one that happens: an ability that answers each of them.
    pub const EACH: i32 = 1;
    pub const ANSWER: i32 = 22;
    pub const DISCARDED: i32 = 13;
    pub const DRAWN: i32 = 17;
    pub const DISCARDING: i32 = 50;
    pub const PAID: i32 = 55;
    pub const PLAYING: i32 = 76;
    pub const READIED: i32 = 394;
    pub const ZAPPED: i32 = 395;
    pub const BATTLE_ZAPS: i32 = 90_422;
    pub const BATTLE_TRICKS: i32 = 90_423;
    pub const DESTROYING: i32 = 90_424;
    pub const DESTROYED: i32 = 90_425;
    pub const BATTLE_STARTED: i32 = 90_426;
    pub const BATTLE_DONE: i32 = 90_427;
    pub const ATTACKER_WON: i32 = 90_428;
    pub const DEFENDER_WON: i32 = 90_429;
    pub const HUNTED: i32 = 90_430;
    pub const HUNTING: i32 = 90_431;
    pub const CHASING: i32 = 90_432;
    pub const CHASED: i32 = 90_433;
    pub const TIE: i32 = 90_434;
    pub const LAST_PART: i32 = 90_438;
    pub const SCORED: i32 = 90_441;
    pub const STUNNED: i32 = 90_443;
    pub const TURNED_DOWN: i32 = 90_444;
    pub const MOVED: i32 = 90_445;
    pub const FACE_DOWN_PLAYED: i32 = 90_446;
    pub const BATTLE_OVER: i32 = 90_450;
    pub const BATTLE_OPENS: i32 = 90_455;
    pub const DEFENDER_CHANGED: i32 = 90_457;
}

/// (R) Events within events. Matches of chance went 3 deep.
const DEEPEST_EVENT: usize = 64;

/// How long something lasts (key 10 of its action).
pub(super) mod lasts {
    pub const BATTLE: i32 = 90_064;
    /// Until the turn ends.
    pub const TURN: [i32; 3] = [7, 14, 20];
    /// These stay when the card they come from leaves.
    pub const PAST_THEIR_SOURCE: [i32; 5] = [0, 7, 20, 22, BATTLE];
}

/// What the other window is told a face-down card is: the bare "Creature", which any card in an
/// inventory counts like, and its own way there.
pub(super) const FACE_DOWN_CARD: (i32, i32) = (100_008_460, 62_435_329);

/// What a player chose, as their window tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Play { card: i32, target: i32, action: i32 },
    Pick { card: i32 },
    Button { button: i32, turn: i32, state: i32 },
}

impl Input {
    pub fn read(class: i32, body: &[u8]) -> Option<Self> {
        let fields = wire::played(class, body).ok()?;
        match class {
            wire::PLAY_CARD => match fields[..] {
                [card, _, _, target, _, _, _, _, _, _, _, action, ..] => {
                    Some(Self::Play { card, target, action })
                }
                _ => None,
            },
            wire::CARD_PICKED => Some(Self::Pick { card: *fields.first()? }),
            wire::BUTTON_PRESSED => {
                let [button, turn, state] = fields.try_into().ok()?;
                Some(Self::Button { button, turn, state })
            }
            _ => None,
        }
    }
}

/// Why a turn did not run to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It needs a choice from this seat.
    Wait(usize),
    /// The last choice was not that player's to make.
    Refused,
    Won(usize),
}

pub(super) type Done<T = ()> = Result<T, Stop>;

#[derive(Clone)]
pub(super) struct Happening {
    event: Event,
    /// Abilities that answered it already.
    used: Vec<(i32, i32)>,
}

#[derive(Clone)]
pub struct Run {
    pub world: World,
    pub dice: Dice,
    pub(super) game: i32,
    part: i32,
    /// The seat whose cards answer first: the active player's, and the defender's from the flips of
    /// a battle to its end (`1044db60` starts with the player who acted last there).
    pub(super) first: usize,
    happening: Vec<Happening>,
    /// Cards whose true name both windows have.
    pub(super) open: BTreeSet<i32>,
    /// Hidden cards that go by a neutral name in the other window, and that name.
    pub(super) stand_ins: BTreeMap<i32, i32>,
    chosen: Vec<(usize, Input)>,
    next: usize,
    /// How often a window must be told its own last choice when it plays the match again.
    pub(super) repeats: usize,
    /// What was said since the turn began, and to whom.
    pub said: Vec<(usize, Vec<u8>)>,
}

/// A seat's number in the game.
pub fn player(seat: usize) -> i32 {
    seat as i32 + 1
}

fn node_of(map: &Map, key: i32) -> Option<&Node> {
    match map.get(&key) {
        Some(Value::Node(node)) => Some(node),
        _ => None,
    }
}

impl Run {
    pub fn new(world: World, dice: Dice, game: i32) -> Self {
        Self {
            world,
            dice,
            game,
            part: TURN[0].0,
            first: 0,
            happening: Vec::new(),
            open: BTreeSet::new(),
            stand_ins: BTreeMap::new(),
            chosen: Vec::new(),
            next: 0,
            repeats: 1,
            said: Vec::new(),
        }
    }

    /// The next turn, `seat`'s, with the choices made in it so far.
    pub fn turn(&mut self, seat: usize, chosen: &[(usize, Input)]) -> Done {
        self.said.clear();
        self.chosen = chosen.to_vec();
        self.next = 0;
        self.world.active = seat;
        self.first = seat;
        self.world.turn += 1;
        let scripts = Arc::clone(&self.world.scripts);
        for (part, rule) in TURN {
            self.part = part;
            if let Some(Some(rule)) = scripts.rules.get(&rule) {
                let this = self.world.avatar(seat);
                self.run(rule, &mut Env { this, duration: 6, ..Env::default() })?;
            }
        }
        self.expire(&lasts::TURN);
        Ok(())
    }

    // What the windows are told.

    pub(super) fn say_all(&mut self, body: Vec<u8>) {
        self.said.push((0, body.clone()));
        self.said.push((1, body));
    }

    pub(super) fn introduce(&mut self, to: usize, card: i32) {
        if let Some(archetype) = self.world.table.archetype(card) {
            let owner = self.world.owner(card) as i32;
            self.said.push((to, wire::introduce(owner, self.game, card, archetype)));
        }
    }

    /// Both windows may know this card from now on.
    pub(super) fn show(&mut self, card: i32) {
        if self.open.insert(card) {
            self.introduce(2 - self.world.owner(card).max(1), card);
            self.keep_stand_ins();
        }
    }

    pub(super) fn event_now(&self) -> i32 {
        self.happening.last().map_or(NO_EVENT, |now| now.event.id)
    }

    pub(super) fn place(&self, state: i32) -> Place {
        Place { state, part: self.part, event: self.event_now() }
    }

    // What the players choose.

    fn hear(&mut self, seat: usize) -> Done<Input> {
        match self.chosen.get(self.next) {
            None => Err(Stop::Wait(seat)),
            Some((from, input)) if *from == seat => {
                self.next += 1;
                self.repeats = 1;
                Ok(*input)
            }
            Some(_) => Err(Stop::Refused),
        }
    }

    /// A button of the bubble that is up in `seat`'s window; the other window is told.
    fn pressed(&mut self, seat: usize, fields: [i32; 3]) {
        self.said.push((1 - seat, wire::button(player(seat), self.game, fields)));
    }

    /// One of `among`, or `None` if the player is done choosing and may be.
    fn pick(&mut self, seat: usize, among: &[i32], may_stop: bool) -> Done<Option<i32>> {
        match self.hear(seat)? {
            Input::Pick { card } if among.contains(&card) => {
                let owner = self.world.owner(card) as i32;
                let inside = self.world.table.thing(card).map_or(0, |thing| thing.inside);
                // Only the one who looked into a deck knows what is there.
                let deck = owner > 0 && inside == self.world.table.places(owner as usize - 1).deck;
                let archetype = if deck && !self.open.contains(&card) {
                    wire::UNKNOWN_CARD
                } else {
                    self.show(card);
                    self.world.table.archetype(card).unwrap_or(0)
                };
                let picked = wire::picked(player(seat), self.game, card, archetype, owner);
                self.said.push((1 - seat, picked));
                Ok(Some(card))
            }
            Input::Button { button: FIRST_BUTTON, turn, state: PICKING }
                if may_stop && turn == self.world.turn as i32 =>
            {
                self.pressed(seat, [FIRST_BUTTON, turn, PICKING]);
                Ok(None)
            }
            _ => Err(Stop::Refused),
        }
    }

    // Playing cards and abilities.

    /// The action's surroundings if `card` may do it now (`104181e0`).
    pub(super) fn ready_to(&self, card: i32, action: i32, automatic: bool, chosen: i32) -> Option<Env> {
        let world = &self.world;
        let script = world.scripts.actions.get(&action)?;
        let set = |key| setting(script, key);
        let event = self.happening.last();
        let fits = |wanted: i32, now: i32| wanted == 0 || wanted == NO_EVENT || wanted == now;
        let answers = match (set(key::EVENT), event) {
            (0 | NO_EVENT, None) => true,
            (wanted, Some(now)) => wanted == now.event.id || wanted == event::EACH,
            _ => false,
        };
        let times = |now: &Happening| now.used.iter().filter(|used| **used == (card, action)).count();
        let spent = set(key::USES) > 0
            && event.is_some_and(|now| times(now) >= set(key::USES) as usize);
        if !world.can_act(card)
            || !answers
            || spent
            || (set(key::AUTOMATIC) == 1) != automatic
            || !fits(set(key::PART), self.part)
        {
            return None;
        }
        let (purse, price) = self.price(card, action);
        if world.number(world.avatar_of(world.owner(card)), purse) < price {
            return None;
        }
        let mut env = Env {
            this: card,
            chosen,
            event: event.map(|now| now.event),
            duration: set(key::DURATION),
            changing: set(key::CHANGING) == 2,
            ..Env::default()
        };
        let condition = set(key::CONDITION);
        let able = condition == 0 || world.ask(condition, &mut env);
        // The cost must be payable too; asking changes nothing.
        let payable = set(key::COST_RULE) == 0 || world.ask(set(key::COST_RULE), &mut env.clone());
        (able && payable).then_some(env)
    }

    /// Where the price is paid from, and how high it is (`10417bd0`).
    fn price(&self, card: i32, action: i32) -> (i32, i32) {
        let world = &self.world;
        let Some(script) = world.scripts.actions.get(&action) else {
            return (prop::COINS, 0);
        };
        let trick = world.number(card, prop::KIND) == kind::TRICK;
        let purse = if trick { prop::STARS } else { prop::COINS };
        let price = if setting(script, key::AUTOMATIC) == 1 || setting(script, key::GROUP) == TO_INVENTORY {
            0
        } else if self.in_hand(card) {
            let change = match world.number(card, prop::COST_CHANGE) {
                0 => 0,
                rule => world.answer(rule, &mut Env { this: card, ..Env::default() }),
            };
            world.number(card, prop::COST).saturating_add(change).max(0)
        } else {
            setting(script, key::PRICE)
        };
        (purse, price)
    }

    fn in_hand(&self, card: i32) -> bool {
        let owner = self.world.owner(card);
        owner > 0
            && self.world.table.thing(card).is_some_and(|thing| {
                thing.inside == self.world.table.places(owner - 1).hand
            })
    }

    /// `seat` plays a card or uses an ability, and the other window is told.
    fn chosen_play(&mut self, seat: usize, card: i32, target: i32, action: i32) -> Done {
        let from_hand = self.in_hand(card);
        let list = if from_hand { prop::PLAYS } else { prop::ABILITIES };
        let on_table = from_hand || self.world.in_play().contains(&card);
        if self.world.owner(card) != seat + 1
            || !on_table
            || !self.world.actions(card, list).contains(&action)
        {
            return Err(Stop::Refused);
        }
        let env = self.ready_to(card, action, false, target).ok_or(Stop::Refused)?;
        // A card that needs a target is told with it, any other without.
        if env.asked != (target != 0) {
            return Err(Stop::Refused);
        }
        let script = self.world.scripts.actions.get(&action);
        let hidden = from_hand
            && script.is_some_and(|script| setting(script, key::GROUP) == TO_INVENTORY)
            && self.world.number(card, prop::KIND) != kind::EVENT;
        let archetype = |card| self.world.table.archetype(card).unwrap_or(0);
        let (name, way) = if hidden { FACE_DOWN_CARD } else { (archetype(card), action) };
        let target = (target != 0).then(|| (target, archetype(target)));
        self.said.push((1 - seat, wire::play(player(seat), self.game, card, name, target, way)));
        if !hidden {
            self.open.insert(card);
        }
        self.play(card, action, env)
    }

    /// `103f66f0`.
    fn play(&mut self, card: i32, action: i32, env: Env) -> Done {
        let (purse, price) = self.price(card, action);
        self.play_for(card, action, env, purse, price)
    }

    /// The same at another price; nothing, where a rule puts the card into play.
    pub(super) fn play_for(&mut self, card: i32, action: i32, mut env: Env, purse: i32, price: i32) -> Done {
        let scripts = Arc::clone(&self.world.scripts);
        let Some(script) = scripts.actions.get(&action) else {
            return Ok(());
        };
        if let Some(now) = self.happening.last_mut() {
            now.used.push((card, action));
        }
        let is_play = setting(script, key::SORT) == 1;
        let comes_in = !self.world.table.in_play().contains(&card);
        let on = env.targets.into_iter().find(|target| *target != 0).unwrap_or(0);
        if is_play {
            self.happens(event::PLAYING, card, on, None)?;
            let before = self.world.grants.len();
            self.world.grants.retain(|one| (one.card, one.value) != (card, CHASE_CANCELLED));
            if self.world.grants.len() < before {
                return Ok(());
            }
        }
        let avatar = self.world.avatar_of(self.world.owner(card));
        if price != 0 {
            let left = self.world.number(avatar, purse) - price;
            self.world.set.insert((avatar, purse), left);
        }
        if let Some(Some(cost)) = scripts.rules.get(&setting(script, key::COST_RULE)) {
            self.run(cost, &mut env.clone())?;
        }
        if is_play {
            self.happens(event::PAID, card, on, None)?;
        }
        if comes_in {
            self.world.table.put(card, on);
            if setting(script, key::GROUP) == TO_INVENTORY {
                let done = self.world.number(avatar, prop::INVENTORY_DONE);
                self.world.set.insert((avatar, prop::INVENTORY_DONE), done + 1);
            }
            self.happens(event::MOVED, card, on, None)?;
        }
        if let Some(Some(effect)) = scripts.rules.get(&setting(script, key::EFFECT)) {
            env.chosen = 0;
            let first = std::mem::replace(&mut self.first, self.world.owner(card).max(1) - 1);
            self.run(effect, &mut env)?;
            self.first = first;
        }
        if is_play {
            let quiet = [prop::POINT, prop::FACE_DOWN, prop::FLIP];
            let quiet = quiet.iter().any(|key| self.world.number(card, *key) != 0);
            let id = if quiet { event::FACE_DOWN_PLAYED } else { event::ANSWER };
            self.happens(id, card, on, None)?;
        }
        Ok(())
    }

    /// Everything that answers an event: first what does so by itself, the active player's cards
    /// before the other's; then both players may (`104e7aa0`). `only`: just this seat's cards.
    pub(super) fn happens(&mut self, id: i32, by: i32, on: i32, only: Option<usize>) -> Done {
        // A panic ends this match (`Matches`); a stack that overflows would end the server.
        assert!(self.happening.len() < DEEPEST_EVENT, "card effects without end: event {id} by {by}");
        self.happening.push(Happening { event: Event { id, by, on }, used: Vec::new() });
        let mut waiting = self.answers(self.first);
        waiting.extend(self.answers(1 - self.first));
        waiting.retain(|(card, _)| only.is_none_or(|only| self.world.owner(*card) == only + 1));
        // Looked at in one order: what a card does by itself is done, what a player may do counts
        // if it can be done when its turn comes, whatever the next card changes.
        let mut asked = false;
        for (card, action) in waiting {
            if !self.world.in_play().contains(&card) {
                continue;
            }
            if let Some(env) = self.ready_to(card, action, true, 0) {
                self.play(card, action, env)?;
            } else {
                asked |= self.ready_to(card, action, false, 0).is_some();
            }
        }
        if id == event::BATTLE_TRICKS {
            self.both_may_answer(self.world.owner(by).max(1) - 1)?;
        } else if asked {
            self.both_may_answer(only.unwrap_or(self.first))?;
        }
        self.happening.pop();
        Ok(())
    }

    /// Every ability `seat` has on the table that waits for what happens now, the cards in the order
    /// they came.
    fn answers(&self, seat: usize) -> Vec<(i32, i32)> {
        let now = self.event_now();
        let mut cards: Vec<i32> =
            self.world.in_play().into_iter().filter(|card| self.world.owner(*card) == seat + 1).collect();
        cards.sort_by_key(|card| self.world.table.since(*card));
        let waits = |action: &i32| {
            let script = self.world.scripts.actions.get(action);
            script.is_some_and(|script| [now, event::EACH].contains(&setting(script, key::EVENT)))
        };
        let of = |card: i32| {
            let all = self.world.actions(card, prop::ABILITIES).into_iter().filter(waits);
            all.map(move |action| (card, action)).collect::<Vec<_>>()
        };
        cards.into_iter().flat_map(of).collect()
    }

    /// Both players answer in turn until neither wants to.
    fn both_may_answer(&mut self, first: usize) -> Done {
        let (mut seat, mut passes) = (first, 0);
        while passes < 2 {
            self.keep_stand_ins();
            let ask = wire::answer(player(seat), self.game, self.part, self.place(ANSWERING));
            self.say_all(ask);
            match self.hear(seat)? {
                Input::Play { card, target, action } => {
                    self.chosen_play(seat, card, target, action)?;
                    // A trick may take a creature out: then there is no battle left to help (`1044dfc0`).
                    if self.event_now() == event::BATTLE_TRICKS && self.fighting() < 2 {
                        return Ok(());
                    }
                    passes = 0;
                }
                Input::Button { button: FIRST_BUTTON, turn, state: ANSWERING }
                    if turn == self.world.turn as i32 =>
                {
                    self.pressed(seat, [FIRST_BUTTON, turn, ANSWERING]);
                    passes += 1;
                }
                _ => return Err(Stop::Refused),
            }
            seat = 1 - seat;
        }
        Ok(())
    }

    /// Whether `seat` has anything to play or use now.
    fn has_moves(&self, seat: usize) -> bool {
        let able = |card: i32, list| {
            let mut all = self.world.actions(card, list).into_iter();
            all.any(|action| self.ready_to(card, action, false, 0).is_some())
        };
        let mut on_table = self.world.in_play().into_iter().filter(|card| self.world.owner(*card) == seat + 1);
        self.world.hand(seat).into_iter().any(|card| able(card, prop::PLAYS))
            || on_table.any(|card| able(card, prop::ABILITIES))
    }

    /// The active player plays cards until "End". That player's own window ends some parts of the
    /// turn itself once there is no move left (`101a85e0`), and asks "Are you sure?" while there is
    /// one, which takes a second press (`101a7cd0`).
    fn play_cards(&mut self) -> Done {
        let seat = self.world.active;
        loop {
            let ends_itself = self.world.number(self.world.avatar(seat), prop::ENDS_ITSELF) > 0;
            let has_moves = self.has_moves(seat);
            match self.hear(seat)? {
                Input::Play { card, target, action } => self.chosen_play(seat, card, target, action)?,
                Input::Button { button: FIRST_BUTTON, turn, state: PLAYING }
                    if turn == self.world.turn as i32 =>
                {
                    self.pressed(seat, [FIRST_BUTTON, turn, PLAYING]);
                    self.repeats = match (has_moves, ends_itself) {
                        (true, _) => 2,
                        (false, ends_itself) => usize::from(!ends_itself),
                    };
                    return Ok(());
                }
                _ => return Err(Stop::Refused),
            }
        }
    }

    // What rules do.

    /// Carries a rule out; the answer is whether it could.
    fn run(&mut self, node: &Node, env: &mut Env) -> Done<bool> {
        Ok(match &node.op {
            Op::Math(math @ (Math::And | Math::Or)) => {
                let left = self.side(&node.left, env)?;
                if left == (*math == Math::And) { self.side(&node.right, env)? } else { left }
            }
            Op::IfThen { condition } => {
                if self.side(&node.left, env)? {
                    self.side(&node.right, env)?
                } else {
                    self.side(condition, env)?
                }
            }
            Op::Each { area, .. } => {
                let own = env.targets[0];
                let all = self.world.each(node, *area, env);
                for card in all {
                    env.targets[0] = card;
                    self.side(&node.left, env)?;
                }
                env.targets[0] = own;
                true
            }
            Op::Action { target, prop, .. } => self.act(&node.keys, *target, *prop, env)?,
            Op::Move { to, from, .. } => self.move_card(*from, *to, env)?,
            Op::Play { .. } => self.play_free(env)?,
            Op::Repeat => {
                let count = node.left.as_ref().map_or(0, |count| self.world.eval(count, env).int());
                for _ in 0..count.min(MOST_REPEATS) {
                    self.side(&node.right, env)?;
                }
                true
            }
            _ => self.world.eval(node, env).yes(),
        })
    }

    fn side(&mut self, side: &Option<Box<Node>>, env: &mut Env) -> Done<bool> {
        match side {
            Some(node) => self.run(node, env),
            None => Ok(false),
        }
    }

    /// `ActionN`: by its target for what concerns the game, else by its key.
    fn act(&mut self, keys: &Map, target: i32, name: i32, env: &mut Env) -> Done<bool> {
        let number = |run: &Self, key: i32, env: &mut Env| {
            keys.get(&key).map(|value| run.world.value(value, env).int())
        };
        let seat = self.world.owner(env.this).max(1) - 1;
        match target {
            IN_ORDER => {
                for step in steps(keys) {
                    self.run(step, env)?;
                }
                return Ok(true);
            }
            YES_OR_NO => {
                let ask = wire::choice(player(seat), self.game, self.place(CHOOSING));
                self.say_all(ask);
                let Input::Button { button, turn, state: CHOOSING } = self.hear(seat)? else {
                    return Err(Stop::Refused);
                };
                // The other window is told this number, and drops an answer with a wrong one.
                if turn != self.world.turn as i32 {
                    return Err(Stop::Refused);
                }
                let Some(option) = steps(keys).nth(usize::try_from(button.saturating_sub(1)).unwrap_or(9)) else {
                    return Err(Stop::Refused);
                };
                self.pressed(seat, [button, turn, CHOOSING]);
                return self.run(option, env);
            }
            CHOOSE_TARGET => {
                let among = self.offered(keys, env);
                let slot = slot(number(self, 25, env).unwrap_or(1)).unwrap_or(0);
                env.targets[slot] = 0;
                if among.is_empty() {
                    return Ok(false);
                }
                env.targets[slot] = self.pick(seat, &among, false)?.unwrap_or(0);
                return Ok(true);
            }
            CHOOSE_SEVERAL => {
                let Some(each) = node_of(keys, 32) else {
                    return Ok(false);
                };
                let mut picked = Vec::new();
                for _ in 0..number(self, 22, env).unwrap_or(0) {
                    let mut among = self.offered(keys, env);
                    among.retain(|card| !picked.contains(card));
                    if among.is_empty() {
                        break;
                    }
                    let Some(card) = self.pick(seat, &among, true)? else {
                        break;
                    };
                    picked.push(card);
                    env.targets[0] = card;
                    self.run(each, env)?;
                }
                return Ok(true);
            }
            DRAW if keys.contains_key(&SHUFFLES) => {
                let deck = self.world.table.places(seat).deck;
                self.world.table.shuffle(seat, &mut self.dice);
                for card in self.world.table.inside(deck) {
                    self.open.remove(&card);
                }
                return Ok(true);
            }
            REVEAL => {
                let [count, from, open] = [22, 26, 27].map(|key| number(self, key, env).unwrap_or(0));
                return self.reveal(from, count, open == 1, env);
            }
            DRAW => {
                let count = number(self, 49, env).unwrap_or(0);
                self.draw(seat, usize::try_from(count).unwrap_or(0))?;
                return Ok(true);
            }
            DO_STEP => {
                match number(self, 34, env) {
                    Some(PLAYING) => self.play_cards()?,
                    Some(HUNTING) => {
                        let hunter = number(self, 48, env).unwrap_or(at::THIS);
                        self.hunt(self.world.card_at(hunter, env))?;
                    }
                    Some(SCORING) => {
                        let [by, column] = [47, 48].map(|key| number(self, key, env).unwrap_or(0));
                        let [by, column] = [by, column].map(|area| self.world.card_at(area, env));
                        self.score_for(by, column, 1)?;
                    }
                    _ => return Ok(false),
                }
                return Ok(true);
            }
            FORGET => {
                let card = self.world.card_at(number(self, 47, env).unwrap_or(0), env);
                let group = number(self, 88, env).unwrap_or(0);
                let scripts = Arc::clone(&self.world.scripts);
                let in_it = |action: &i32| {
                    scripts.actions.get(action).is_some_and(|script| setting(script, key::GROUP) == group)
                };
                self.world.grants.retain(|one| {
                    (one.card, one.prop) != (card, prop::ABILITIES) || !in_it(&one.value)
                });
                return Ok(true);
            }
            TELL => {
                if let Some([by, on, id]) = told(keys) {
                    let (by, on) = (self.world.card_at(by, env), self.world.card_at(on, env));
                    self.happens(id, by, on, None)?;
                }
                return Ok(true);
            }
            _ => {}
        }
        if let Some(Value::Map(sides)) = keys.get(&BATTLE) {
            let sides = [0, 1].map(|side| {
                sides.get(&side).map(|value| self.world.value(value, env).cards()).unwrap_or_default()
            });
            self.battle(sides)?;
            return Ok(true);
        }
        let card = self.world.card_at(target, env);
        if card == 0 {
            return Ok(true);
        }
        let (source, duration) = (env.this, env.duration);
        let granted = |prop, value| Grant { card, prop, value, source, duration };
        if keys.contains_key(&DESTROY) {
            self.destroy(card)?;
        } else if keys.contains_key(&CHASE) {
            self.chase(card)?;
        } else if keys.contains_key(&DISCARD) {
            self.discard(card)?;
        } else if let Some(value) = number(self, SET, env) {
            self.set(card, name, value)?;
        } else if let Some(amount) = keys.get(&ADD) {
            // "This" is the changed card, for a number worked out once as well (`100483a0`).
            let amount = match amount {
                Value::Node(node) if env.changing => (**node).clone(),
                _ => {
                    let mut env = Env { this: card, origin: source, ..*env };
                    Node::number(self.world.value(amount, &mut env).int())
                }
            };
            self.world.modifiers.push(Modifier { card, prop: name, amount, source, duration });
        } else if let Some(keyword) = number(self, GIVE_KEYWORD, env) {
            self.world.grants.push(granted(prop::KEYWORDS, keyword));
        } else if let Some(keyword) = number(self, TAKE_KEYWORD, env) {
            if duration == 0 {
                self.world.take_keyword(card, keyword);
            } else if self.world.has_keyword(card, keyword) {
                self.world.taken.push(granted(prop::KEYWORDS, keyword));
            }
        } else if let Some(ability) = number(self, GIVE_ABILITY, env) {
            self.world.grants.push(granted(prop::ABILITIES, ability));
        }
        Ok(true)
    }

    fn offered(&self, keys: &Map, env: &mut Env) -> Vec<i32> {
        env.chosen = 0;
        node_of(keys, 30).map(|node| self.world.eval(node, env).cards()).unwrap_or_default()
    }

    /// `1008f170`, `1008f310`.
    fn set(&mut self, card: i32, name: i32, value: i32) -> Done {
        let spared = match (name, value) {
            (prop::STATE, STUNNED) => self.world.has_keyword(card, CANNOT_BE_STUNNED),
            (prop::STATE, READY) => self.world.has_keyword(card, CANNOT_BE_READIED),
            _ => false,
        };
        if spared {
            return Ok(());
        }
        self.world.set.insert((card, name), value);
        let id = match (name, value) {
            (prop::STATE, READY) => event::READIED,
            (prop::STATE, STUNNED) => event::STUNNED,
            (prop::STATE, _) => event::ZAPPED,
            (prop::FACE_DOWN, 1) => event::TURNED_DOWN,
            _ => return Ok(()),
        };
        self.happens(id, card, card, None)
    }

    pub(super) fn expire(&mut self, durations: &[i32]) {
        self.world.modifiers.retain(|one| !durations.contains(&one.duration));
        self.world.grants.retain(|one| !durations.contains(&one.duration));
        self.world.taken.retain(|one| !durations.contains(&one.duration));
    }
}

/// Targets of [`Run::act`] that mean the game.
pub const IN_ORDER: i32 = 10;
pub const YES_OR_NO: i32 = 13;
pub const CHOOSE_TARGET: i32 = 14;
pub const CHOOSE_SEVERAL: i32 = 6;
pub const DRAW: i32 = 7;
pub const REVEAL: i32 = 9;
pub const DO_STEP: i32 = 22;
pub const FORGET: i32 = 95;
pub const TELL: i32 = 27;
/// With this key a draw is a shuffle of the deck instead.
pub const SHUFFLES: i32 = 21;
/// (R) More than any deck holds.
const MOST_REPEATS: i32 = 100;
/// Keys of what is done to a card.
pub const GIVE_ABILITY: i32 = 2;
pub const DISCARD: i32 = 4;
pub const GIVE_KEYWORD: i32 = 5;
pub const TAKE_KEYWORD: i32 = 6;
pub const ADD: i32 = 17;
pub const SET: i32 = 20;
pub const DESTROY: i32 = 90_001;
pub const BATTLE: i32 = 90_002;
pub const CHASE: i32 = 90_003;

/// The target of [`Env`] an action fills or a move means, as they number them.
pub fn slot(number: i32) -> Option<usize> {
    match number {
        1 => Some(0),
        2 => Some(1),
        48 | 1_058 => Some(2),
        55 | 1_059 => Some(3),
        _ => None,
    }
}

/// The steps of a sequence, or the answers to a question.
pub fn steps(keys: &Map) -> impl Iterator<Item = &Node> {
    let all = match keys.get(&28) {
        Some(Value::List(all)) => all.as_slice(),
        _ => &[],
    };
    all.iter().filter_map(|step| match step {
        Value::Node(node) => Some(&**node),
        _ => None,
    })
}

/// Who, to whom, what: the event a rule tells of.
pub fn told(keys: &Map) -> Option<[i32; 3]> {
    let get = |at: i32| match keys.get(&0)? {
        Value::IntMap(map) => map.get(&at).copied(),
        Value::Map(map) => match map.get(&at)? {
            Value::Int(value) => Some(*value),
            _ => None,
        },
        _ => None,
    };
    Some([get(0)?, get(1)?, get(2)?])
}
