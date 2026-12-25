//! The state of one match as the scripts see it, and the answers to their questions. Nothing here
//! changes the match: [`super::run`] does that.
//!
//! The numbers are the client's own (`FreeRealmsTCG.dll`): the operands of an expression
//! (`ValueN`), the filters of a query (`10468590`) and the native questions
//! (`Macro`). See `notes/Research/TCG Player Matches.md`.
use super::{
    script::{Action, Map, Math, Node, Op, Scripts, Value},
    table::Table,
};
use std::{collections::BTreeMap, sync::Arc};

/// Properties of a card.
pub mod prop {
    pub const NAME: i32 = 1;
    pub const KEYWORDS: i32 = 2;
    pub const KIND: i32 = 28;
    /// Whose card it is, as that player's avatar.
    pub const CONTROLLER: i32 = 158;
    pub const DEAD: i32 = 409;
    pub const PLAYS: i32 = 566;
    pub const ABILITIES: i32 = 567;
    pub const LIKE: i32 = 569;
    /// (R) Which card it is.
    pub const ARCHETYPE: i32 = 762;
    pub const NUMBER: i32 = 574;
    pub const COST: i32 = 576;
    /// A rule that says what is added to the cost.
    pub const COST_CHANGE: i32 = 91_352;
    /// How many cards winning an attack or a hunt scores.
    pub const WON_POINTS: i32 = 91_333;
    pub const HUNT_POINTS: i32 = 91_334;
    /// The card it lies on.
    pub const ON: i32 = 624;
    pub const RULE: i32 = 671;
    pub const SECOND_RULE: i32 = 675;
    /// More keywords a query asks for.
    pub const KEYWORDS_2: i32 = 326;
    pub const KEYWORDS_3: i32 = 327;
    pub const SYMBOLS: [i32; 4] = [91_311, 91_312, 91_313, 91_314];
    pub const ATTACK: i32 = 91_316;
    pub const DEFENCE: i32 = 91_317;
    pub const ROLE: i32 = 91_324;
    pub const TURN: i32 = 91_327;
    pub const POINT: i32 = 91_331;
    pub const INVENTORY_ALLOWED: i32 = 91_335;
    pub const INVENTORY_DONE: i32 = 91_336;
    /// On an avatar: its window ends this part of the turn itself once nothing can be played.
    pub const ENDS_ITSELF: i32 = 91_335;
    pub const FLIP: i32 = 91_337;
    pub const SCORES_IN_DEFENCE: i32 = 91_338;
    pub const STATE: i32 = 91_344;
    pub const FACE_DOWN: i32 = 91_349;
    pub const COINS: i32 = 91_350;
    pub const STARS: i32 = 91_355;
    pub const STAR_VALUE: i32 = 91_363;
}

/// Values of [`prop::KIND`].
pub mod kind {
    /// What a query calls the players' avatars, and every card.
    pub const PLAYER: i32 = 20;
    pub const ANY: i32 = 25;
    pub const AVATAR: i32 = 90_073;
    pub const CREATURE: i32 = 90_074;
    pub const EVENT: i32 = 90_075;
    pub const TRICK: i32 = 90_076;
    pub const HUNT_PLACE: i32 = 90_077;
}

/// Values of [`prop::STATE`].
pub const READY: i32 = 90_006;
pub const ZAPPED: i32 = 90_007;
pub const STUNNED: i32 = 90_008;

/// Values of [`prop::ROLE`]; a query for the first means either.
const IN_BATTLE: i32 = 90_002;
pub const ATTACKER: i32 = 90_003;
pub const DEFENDER: i32 = 90_004;

/// Keywords the engine itself asks about.
pub const CHASE_CANCELLED: i32 = 90_528;
const CANNOT_ACT: i32 = 91_089;
const HUNTS_PAST_ENEMIES: i32 = 90_534;
const HUNTS_WITH_EMPTY_HAND: i32 = 90_543;
const PLAYER_CANNOT_HUNT: i32 = 90_520;
/// The next discard or destruction does not happen, and uses it up.
pub const SAVED: i32 = 90_509;
pub const SAVED_FROM_CHASE: i32 = 90_537;
pub const CANNOT_BE_DESTROYED: i32 = 90_526;
pub const CANNOT_BE_STUNNED: i32 = 90_514;
pub const CANNOT_BE_READIED: i32 = 90_516;
/// Out of a battle that goes on.
pub const WITHDRAWN: i32 = 90_518;
/// Its owner scores this card itself, not the top one.
pub const SCORES_ITSELF: i32 = 90_610;
pub const PLAYER_CANNOT_SCORE: i32 = 90_541;

/// Where an expression points.
pub mod at {
    pub const THIS: i32 = 1;
    pub const TARGET_1: i32 = 2;
    pub const TARGET_2: i32 = 3;
    /// The card "this" lies on.
    pub const ON_WHAT: i32 = 5;
    /// The card that brought a change about, as the change's amount sees it.
    pub const ORIGIN: i32 = 55;
    pub const TARGET_3: i32 = 58;
    pub const TARGET_4: i32 = 59;
    pub const CANDIDATE: i32 = 60;
    /// The card the origin lies on.
    pub const ON_ORIGIN: i32 = 61;
    pub const ACTIVE_AVATAR: i32 = 62;
    pub const OWN_AVATAR: i32 = 90_078;
    pub const SAME_AVATAR: i32 = 90_079;
}

/// Where a query looks.
pub mod pile {
    pub const CHOICE: i32 = 1;
    pub const TARGET_2: i32 = 2;
    pub const DECK: i32 = 7;
    /// The cards last revealed; they stay where they are.
    pub const REVEALED: i32 = 9;
    pub const DISCARD: i32 = 11;
    pub const HAND: i32 = 12;
    pub const THIS: i32 = 17;
    pub const IN_PLAY: i32 = 24;
    /// The card "this" lies on.
    pub const ON_WHAT: i32 = 25;
    pub const ORIGIN: i32 = 1_055;
    pub const TARGET_3: i32 = 1_058;
    pub const TARGET_4: i32 = 1_059;
    pub const CANDIDATE: i32 = 1_060;
    pub const ACTIVE_AVATAR: i32 = 1_062;
    pub const FLIPS: i32 = 90_203;
}

pub const COUNT: i32 = 7;
pub const LIST: i32 = 3;

pub const NO_EVENT: i32 = 27;

/// The native questions of a rule.
pub mod question {
    pub const ENEMY: i32 = 3;
    pub const LAST_MATCH: i32 = 5;
    pub const CAN_PLAY_HERE: i32 = 90_002;
    pub const CAN_HUNT: i32 = 90_003;
}

/// Two numbers a rule puts aside for itself (`SetEnv`, then `ValueN`).
pub const ASIDE: [i32; 2] = [52, 53];
const FALSE: i32 = 66;
const TRUE: i32 = 67;
/// A keyword with this bit is one the card must not have.
const NOT: i32 = 0x7fff_ffff;
/// (R) How deep rules may call each other; the original ones stay far below it.
const MAX_DEPTH: u32 = 40;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Nothing,
    Int(i32),
    Text(String),
    /// Card numbers, or a property with several values.
    List(Vec<i32>),
}

impl Val {
    pub fn yes(&self) -> bool {
        match self {
            Self::Nothing => false,
            Self::Int(value) => *value != 0,
            Self::Text(_) => true,
            Self::List(all) => !all.is_empty(),
        }
    }

    pub fn int(&self) -> i32 {
        match self {
            Self::Int(value) => *value,
            Self::List(all) => all.first().copied().unwrap_or(0),
            _ => 0,
        }
    }

    pub fn cards(self) -> Vec<i32> {
        match self {
            Self::List(all) => all,
            Self::Int(card) if card != 0 => vec![card],
            _ => Vec::new(),
        }
    }

    /// Equal, or one of the several on either side. A property a card lacks counts as 0.
    fn fits(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(one), Self::Text(two)) => one == two,
            (Self::Text(_), _) | (_, Self::Text(_)) => false,
            (Self::List(one), Self::List(two)) => one.iter().any(|value| two.contains(value)),
            (Self::List(all), one) | (one, Self::List(all)) => all.contains(&one.int()),
            (one, two) => one.int() == two.int(),
        }
    }
}

impl From<bool> for Val {
    fn from(yes: bool) -> Self {
        Self::Int(i32::from(yes))
    }
}

/// Something the scripts may answer: what happened, which card did it and what it did it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: i32,
    pub by: i32,
    pub on: i32,
}

/// What an expression refers to while it is worked out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Env {
    pub this: i32,
    pub targets: [i32; 4],
    /// The card that brought about the change being worked out.
    pub origin: i32,
    pub aside: [i32; 2],
    /// The player `SetEnv` chose, 0 for none.
    pub selected: usize,
    pub candidate: i32,
    pub event: Option<Event>,
    /// The card the last question about an event was about.
    pub last: i32,
    /// The card a player chose, for the question that asks for one.
    pub chosen: i32,
    /// Such a question was asked.
    pub asked: bool,
    /// How long what this action does lasts.
    pub duration: i32,
    /// The amounts it adds are worked out anew each time, not once.
    pub changing: bool,
    pub(super) depth: u32,
}

/// Something added to a property while it lasts: a number, or an expression that is worked out
/// anew each time it is looked at, with the card it changes as "this" (`100483a0`, `10048b70`).
#[derive(Clone, Debug)]
pub struct Modifier {
    pub card: i32,
    pub prop: i32,
    pub amount: Node,
    pub source: i32,
    pub duration: i32,
}

/// A keyword ([`prop::KEYWORDS`]) or an ability ([`prop::ABILITIES`]) a card has for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub card: i32,
    pub prop: i32,
    pub value: i32,
    pub source: i32,
    pub duration: i32,
}

#[derive(Clone)]
pub struct World {
    pub scripts: Arc<Scripts>,
    pub table: Table,
    pub set: BTreeMap<(i32, i32), i32>,
    pub grants: Vec<Grant>,
    /// Keywords taken away for a time only: they come back when it is over.
    pub taken: Vec<Grant>,
    pub modifiers: Vec<Modifier>,
    pub revealed: Vec<i32>,
    pub turn: u32,
    /// The seat whose turn it is.
    pub active: usize,
}

impl World {
    /// A property as the card, or the card it is like, has it printed.
    pub fn printed<'a>(scripts: &'a Scripts, archetype: i32, key: i32) -> Option<&'a Value> {
        let mut id = archetype;
        // (R) The original cards are at most two steps from their base.
        for _ in 0..8 {
            let props: &Map = &scripts.cards.get(&id)?.props;
            if let Some(value) = props.get(&key) {
                return Some(value);
            }
            match props.get(&prop::LIKE) {
                Some(Value::Int(like)) => id = *like,
                _ => return None,
            }
        }
        None
    }

    pub fn owner(&self, card: i32) -> usize {
        self.table.thing(card).map_or(0, |thing| thing.owner)
    }

    pub fn avatar_of(&self, owner: usize) -> i32 {
        if owner == 0 { 0 } else { self.table.places(owner - 1).avatar }
    }

    pub fn avatar(&self, seat: usize) -> i32 {
        self.table.places(seat).avatar
    }

    pub fn number(&self, card: i32, key: i32) -> i32 {
        self.get(card, key, 0).int()
    }

    pub fn has_keyword(&self, card: i32, keyword: i32) -> bool {
        let this = |one: &&Grant| (one.card, one.prop, one.value) == (card, prop::KEYWORDS, keyword);
        let printed = matches!(self.fixed(card, prop::KEYWORDS), Val::List(all) if all.contains(&keyword));
        let times = self.grants.iter().filter(this).count() + usize::from(printed);
        times > self.taken.iter().filter(this).count()
    }

    pub fn take_keyword(&mut self, card: i32, keyword: i32) {
        let given = |one: &Grant| (one.card, one.prop, one.value) == (card, prop::KEYWORDS, keyword);
        if let Some(at) = self.grants.iter().position(given) {
            self.grants.remove(at);
        }
    }

    fn fixed(&self, card: i32, key: i32) -> Val {
        let printed = self.table.archetype(card).and_then(|id| Self::printed(&self.scripts, id, key));
        match printed {
            Some(Value::Int(value)) => Val::Int(*value),
            Some(Value::Bool(value)) => Val::from(*value),
            Some(Value::Ints(all)) => Val::List(all.clone()),
            Some(Value::Text(text)) => Val::Text(text.clone()),
            _ => Val::Nothing,
        }
    }

    fn get(&self, card: i32, key: i32, depth: u32) -> Val {
        match key {
            prop::NUMBER => return Val::Int(card),
            prop::CONTROLLER => return Val::Int(self.avatar_of(self.owner(card))),
            prop::ON => return Val::Int(self.table.thing(card).map_or(0, |thing| thing.inside)),
            prop::ARCHETYPE => return Val::Int(self.table.archetype(card).unwrap_or(0)),
            prop::TURN => return Val::Int(self.turn as i32),
            _ => {}
        }
        let base = match self.set.get(&(card, key)) {
            Some(value) => Val::Int(*value),
            None => self.fixed(card, key),
        };
        let mut more = 0_i32;
        let mut changed = false;
        for modifier in self.modifiers.iter().filter(|one| one.card == card && one.prop == key) {
            let mut env =
                Env { this: card, origin: modifier.source, depth: depth + 1, ..Env::default() };
            more = more.saturating_add(self.eval(&modifier.amount, &mut env).int());
            changed = true;
        }
        // `1005ec10`: what is changed never goes below nothing.
        if changed { Val::Int(base.int().saturating_add(more).max(0)) } else { base }
    }

    /// Lies open on the table, or face down in an inventory. A battle's flips do not count: a
    /// rule that offers every ready creature does not offer a flipped one.
    pub fn in_play(&self) -> Vec<i32> {
        let flips = [0, 1].map(|seat| self.table.places(seat).flip_card);
        let flipped = |card: &i32| self.table.thing(*card).is_some_and(|thing| flips.contains(&thing.inside));
        let mut all = self.table.in_play();
        all.retain(|card| !flipped(card));
        all
    }

    /// A card as an expression names it.
    pub fn card_at(&self, area: i32, env: &Env) -> i32 {
        match area {
            at::THIS => env.this,
            at::TARGET_1 => env.targets[0],
            at::TARGET_2 => env.targets[1],
            at::TARGET_3 => env.targets[2],
            at::TARGET_4 => env.targets[3],
            at::ORIGIN => env.origin,
            at::ON_ORIGIN => self.number(env.origin, prop::ON),
            at::CANDIDATE => env.candidate,
            at::ACTIVE_AVATAR => self.avatar(self.active),
            at::OWN_AVATAR | at::SAME_AVATAR => self.avatar_of(self.owner(env.this)),
            at::ON_WHAT => self.number(env.this, prop::ON),
            _ => 0,
        }
    }

    pub fn rule(&self, id: i32) -> Option<&Node> {
        self.scripts.rules.get(&id)?.as_ref()
    }

    /// A rule's answer. (R) A rule that is missing or calls itself without end says no.
    pub fn ask(&self, id: i32, env: &mut Env) -> bool {
        match self.rule(id) {
            Some(node) if env.depth < MAX_DEPTH => {
                env.depth += 1;
                let answer = self.eval(node, env).yes();
                env.depth -= 1;
                answer
            }
            _ => false,
        }
    }

    /// A rule's answer where it is a number.
    pub fn answer(&self, id: i32, env: &mut Env) -> i32 {
        self.rule(id).map_or(0, |node| self.eval(node, env).int())
    }

    pub fn value(&self, value: &Value, env: &mut Env) -> Val {
        match value {
            Value::Bool(yes) => Val::from(*yes),
            Value::Int(value) => Val::Int(*value),
            Value::Text(text) => Val::Text(text.clone()),
            Value::Ints(all) => Val::List(all.clone()),
            Value::Node(node) => self.eval(node, env),
            _ => Val::Nothing,
        }
    }

    /// The cards of `among` that a query asks for. Its own terms are worked out once, then every
    /// card is held against them.
    fn query(&self, filters: &Map, among: Vec<i32>, env: &mut Env) -> Vec<i32> {
        let wanted: Vec<(i32, Val)> =
            filters.iter().map(|(key, value)| (*key, self.value(value, env))).collect();
        let fits = |card: &i32| wanted.iter().all(|(key, want)| self.passes(*card, *key, want, env));
        among.into_iter().filter(fits).collect()
    }

    fn passes(&self, card: i32, key: i32, want: &Val, env: &Env) -> bool {
        match key {
            prop::KEYWORDS | prop::KEYWORDS_2 | prop::KEYWORDS_3 => {
                let keyword = want.int();
                self.has_keyword(card, keyword & NOT) == (keyword >= 0)
            }
            prop::KIND if want.int() == kind::ANY => true,
            prop::KIND if want.int() == kind::PLAYER => self.number(card, prop::KIND) == kind::AVATAR,
            prop::CONTROLLER => {
                let owner = self.owner(card);
                owner > 0 && (want.int() == owner as i32 || want.int() == self.avatar_of(owner))
            }
            prop::RULE | prop::SECOND_RULE => {
                self.ask(want.int(), &mut Env { candidate: card, ..*env })
            }
            prop::ROLE if want.int() == IN_BATTLE => {
                matches!(self.number(card, key), ATTACKER | DEFENDER)
            }
            _ => self.get(card, key, env.depth).fits(want),
        }
    }

    /// The cards an "each" goes through.
    pub fn each(&self, node: &Node, area: i32, env: &mut Env) -> Vec<i32> {
        let cards = self.cards_of(area, env).unwrap_or_default();
        self.query(&node.filters, cards, env)
    }

    pub fn hand(&self, seat: usize) -> Vec<i32> {
        self.table.inside(self.table.places(seat).hand)
    }

    pub fn cards_of(&self, place: i32, env: &Env) -> Option<Vec<i32>> {
        let seat = self.owner(env.this).checked_sub(1);
        match place {
            pile::IN_PLAY => Some(self.in_play()),
            pile::HAND => Some(self.hand(seat?)),
            pile::DECK => Some(self.table.inside(self.table.places(seat?).deck)),
            pile::DISCARD => Some(self.table.inside(self.table.places(seat?).discard)),
            pile::REVEALED => Some(self.revealed.clone()),
            pile::FLIPS => Some(self.table.inside(self.table.places(seat?).flip_card)),
            _ => None,
        }
    }

    pub fn eval(&self, node: &Node, env: &mut Env) -> Val {
        if env.depth > MAX_DEPTH {
            return Val::Nothing;
        }
        env.depth += 1;
        let answer = self.expression(node, env);
        env.depth -= 1;
        answer
    }

    fn side(&self, side: &Option<Box<Node>>, env: &mut Env) -> Val {
        side.as_ref().map_or(Val::Nothing, |node| self.eval(node, env))
    }

    fn expression(&self, node: &Node, env: &mut Env) -> Val {
        match &node.op {
            Op::Math(math) => self.math(*math, node, env),
            Op::IfThen { condition } => {
                if self.side(&node.left, env).yes() {
                    self.side(&node.right, env)
                } else {
                    self.side(condition, env)
                }
            }
            Op::Value { prop, node_prop, value, extra, .. } => match (*node_prop, *prop) {
                (TRUE, _) => Val::from(true),
                (FALSE, _) => Val::from(false),
                (aside, _) if aside == ASIDE[0] => Val::Int(env.aside[0]),
                (aside, _) if aside == ASIDE[1] => Val::Int(env.aside[1]),
                (_, 0) => self.value(value, env),
                (_, prop) => self.get(self.card_at(extra[1], env), prop, env.depth),
            },
            Op::Sum { area, key } => {
                let cards = self.cards_of(*area, env).unwrap_or_default();
                let cards = self.query(&node.filters, cards, env);
                let each = cards.iter().map(|card| self.get(*card, *key, env.depth).int());
                Val::Int(each.fold(0, i32::saturating_add))
            }
            Op::Pile { pile, compare, .. } => {
                let cards = self.cards_of(*pile, env).unwrap_or_default();
                let cards = self.query(&node.filters, cards, env);
                if *compare == COUNT { Val::Int(cards.len() as i32) } else { Val::List(cards) }
            }
            Op::Target { pile, not, other, .. } => {
                if let Some(Value::Node(all)) = other {
                    env.asked = true;
                    let all = self.eval(all, env).cards();
                    let chosen = env.chosen;
                    if chosen == 0 {
                        return Val::List(all);
                    }
                    if all.contains(&chosen) {
                        env.targets[0] = chosen;
                    }
                    return Val::from(all.contains(&chosen));
                }
                let one = match *pile {
                    pile::CHOICE => {
                        let mut among = self.in_play();
                        // A card just being played lies nowhere yet, but can be meant.
                        let played = env.event.map_or(0, |event| event.by);
                        if played != 0 && !among.contains(&played) {
                            among.push(played);
                        }
                        return Val::List(self.query(&node.filters, among, env));
                    }
                    pile::THIS => env.this,
                    pile::TARGET_2 => env.targets[1],
                    pile::TARGET_3 => env.targets[2],
                    pile::TARGET_4 => env.targets[3],
                    pile::ORIGIN => env.origin,
                    pile::ON_WHAT => self.number(env.this, prop::ON),
                    pile::CANDIDATE => env.candidate,
                    pile::ACTIVE_AVATAR => self.avatar(self.active),
                    _ => 0,
                };
                let fits = one != 0 && !self.query(&node.filters, vec![one], env).is_empty();
                Val::from(fits != *not)
            }
            Op::LastAction { event, by } => {
                let Some(last) = env.event.filter(|last| last.id == *event) else {
                    return Val::from(false);
                };
                let card = if *by == 1 { last.by } else { last.on };
                let fits = card != 0 && !self.query(&node.filters, vec![card], env).is_empty();
                if fits {
                    env.last = card;
                }
                Val::from(fits)
            }
            Op::Macro { id } => {
                // Key 47 names the card asked about.
                let area = node.keys.get(&47).map_or(at::THIS, |area| self.value(area, env).int());
                Val::from(self.native(*id, self.card_at(area, env), env))
            }
            Op::SetEnvironment { area, .. } => self.point(node, *area, env),
            // `HasProp`: a mark printed on this card.
            Op::HasProp { extra } => Val::from(self.get(env.this, extra[0], env.depth).yes()),
            // What only an action does is taken as possible (`104181e0` asks a cost this way).
            _ => Val::from(true),
        }
    }

    fn math(&self, math: Math, node: &Node, env: &mut Env) -> Val {
        let left = self.side(&node.left, env);
        match math {
            Math::And if !left.yes() => return Val::from(false),
            Math::Or if left.yes() => return Val::from(true),
            Math::Neg => return Val::Int(left.int().saturating_neg()),
            _ => {}
        }
        let right = self.side(&node.right, env);
        let (one, two) = (left.int(), right.int());
        match math {
            Math::And | Math::Or => Val::from(right.yes()),
            Math::Eq => Val::from(left.fits(&right)),
            Math::Ne => Val::from(!left.fits(&right)),
            Math::Lt => Val::from(one < two),
            Math::Gt => Val::from(one > two),
            Math::Ge => Val::from(one >= two),
            Math::Le => Val::from(one <= two),
            Math::Add => Val::Int(one.saturating_add(two)),
            Math::Sub => Val::Int(one.saturating_sub(two)),
            Math::Mul => Val::Int(one.saturating_mul(two)),
            Math::Div => Val::Int(one.checked_div(two).unwrap_or(0)),
            Math::Mod => Val::Int(one.checked_rem(two).unwrap_or(0)),
            Math::Min => Val::Int(one.min(two)),
            Math::Max => Val::Int(one.max(two)),
            Math::Neg => Val::Int(one.saturating_neg()),
        }
    }

    /// `SetEnv`: key 47 points a target at a card, 79 at a player's avatar and chooses that
    /// player, 52 and 53 put a number aside; 57 and 60 only change what the window shows.
    fn point(&self, node: &Node, area: i32, env: &mut Env) -> Val {
        for (at, key) in ASIDE.iter().enumerate() {
            if let Some(value) = node.keys.get(key) {
                env.aside[at] = self.value(value, env).int();
                return Val::from(true);
            }
        }
        let card = if let Some(value) = node.keys.get(&47) {
            self.value(value, env).int()
        } else if let Some(value) = node.keys.get(&79) {
            let avatar = match self.value(value, env).int() {
                owner @ 1..=2 => self.avatar_of(owner as usize),
                avatar => avatar,
            };
            env.selected = self.owner(avatar);
            avatar
        } else {
            return Val::from(true);
        };
        match area {
            1 => env.targets[0] = card,
            2 => env.targets[1] = card,
            pile::TARGET_3 => env.targets[2] = card,
            pile::TARGET_4 => env.targets[3] = card,
            _ => {}
        }
        Val::from(card != 0)
    }

    fn native(&self, id: i32, card: i32, env: &Env) -> bool {
        match id {
            question::ENEMY => self.owner(env.candidate) != self.owner(env.this),
            question::LAST_MATCH => env.candidate != 0 && env.candidate == env.last,
            // A creature into any column, a trick to any creature the rule offers.
            question::CAN_PLAY_HERE => {
                let on = self.number(env.candidate, prop::KIND);
                match self.number(card, prop::KIND) {
                    kind::CREATURE => on == kind::HUNT_PLACE,
                    kind::TRICK => on == kind::CREATURE,
                    _ => false,
                }
            }
            question::CAN_HUNT => self.can_hunt(card),
            _ => false,
        }
    }

    /// Ready, and no enemy that is not stunned in its column.
    fn can_hunt(&self, card: i32) -> bool {
        let owner = self.owner(card);
        let ready = self.number(card, prop::KIND) == kind::CREATURE
            && self.can_act(card)
            && self.number(card, prop::STATE) == READY
            && !self.has_keyword(self.avatar_of(owner), PLAYER_CANNOT_HUNT);
        if !ready || owner == 0 {
            return false;
        }
        if self.has_keyword(card, HUNTS_WITH_EMPTY_HAND) && !self.hand(owner - 1).is_empty() {
            return false;
        }
        let column = self.number(card, prop::ON);
        let blocks = |other: &i32| {
            self.owner(*other) != owner
                && self.number(*other, prop::ON) == column
                && self.number(*other, prop::KIND) == kind::CREATURE
                && self.number(*other, prop::POINT) == 0
                && matches!(self.number(*other, prop::STATE), READY | ZAPPED)
        };
        self.has_keyword(card, HUNTS_PAST_ENEMIES) || !self.in_play().iter().any(blocks)
    }

    /// Points, face-down cards and flips do nothing (`104181e0`).
    pub fn can_act(&self, card: i32) -> bool {
        [prop::POINT, prop::FACE_DOWN, prop::FLIP].iter().all(|key| self.number(card, *key) == 0)
            && !self.has_keyword(card, CANNOT_ACT)
    }

    /// The scripts of a card's plays or abilities.
    pub fn actions(&self, card: i32, list: i32) -> Vec<i32> {
        let mut all = self.fixed(card, list).cards();
        let granted = self.grants.iter().filter(|one| one.card == card && one.prop == list);
        all.extend(granted.map(|one| one.value));
        all
    }

    pub fn points(&self, seat: usize) -> usize {
        let mine = |card: &&i32| self.owner(**card) == seat + 1 && self.number(**card, prop::POINT) != 0;
        self.in_play().iter().filter(mine).count()
    }
}

pub fn setting(action: &Action, key: i32) -> i32 {
    match action.props.get(&key) {
        Some(Value::Int(value)) => *value,
        Some(Value::Bool(yes)) => i32::from(*yes),
        _ => 0,
    }
}
