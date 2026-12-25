//! Which cards the engine can run. A card is known if everything its scripts may reach is something
//! [`super::world`] and [`super::run`] do; any other is refused by name before a match, never
//! played wrongly.
use super::{
    moves::{CHOSEN_HAND, OWN_DECK, OWN_HAND},
    reveal::{CHOSEN_CARD, CHOSEN_DECK, HAND, HAND_QUESTIONS, OWN_DISCARDS},
    run::{self, event, key, steps, told},
    script::{Action, Map, Node, Op, Scripts, Value},
    world::{
        CANNOT_BE_DESTROYED, CANNOT_BE_READIED, CANNOT_BE_STUNNED, CHASE_CANCELLED, COUNT, LIST,
        NO_EVENT, PLAYER_CANNOT_SCORE, SAVED, SAVED_FROM_CHASE, SCORES_ITSELF, WITHDRAWN, World, at,
        kind, pile, prop, question, setting,
    },
};
use std::collections::BTreeSet;

/// Properties that would change how the engine must treat the card, and do nothing here yet:
/// standing keywords, marks, and prices that depend on the column.
const NOT_YET: [i32; 4] = [prop::KEYWORDS, 91_321, 91_356, 91_357];
/// What a query can ask of a card.
const FILTERS: [i32; 22] = [
    prop::ARCHETYPE,
    prop::NAME, prop::KEYWORDS, prop::KEYWORDS_2, prop::KEYWORDS_3, prop::KIND, prop::CONTROLLER,
    prop::DEAD, prop::NUMBER, prop::COST, prop::ON, prop::RULE, prop::SECOND_RULE, 91_309, 91_318,
    prop::ROLE, prop::POINT, prop::FLIP, prop::STATE, prop::FACE_DOWN, prop::TURN, prop::COINS,
];
/// What a rule can read of a card, add up or change; 91_330, 91_358 and 92_029 are only numbers
/// that rules keep for each other.
const READ: [i32; 25] = [
    prop::NAME, prop::CONTROLLER, prop::NUMBER, prop::ON, prop::ATTACK, prop::DEFENCE, prop::ROLE,
    prop::TURN, prop::INVENTORY_ALLOWED, prop::INVENTORY_DONE, prop::STATE, prop::FACE_DOWN,
    prop::COINS, prop::STARS, prop::HUNT_POINTS, prop::SCORES_IN_DEFENCE, 91_330, 91_358, 91_362,
    92_029, prop::SYMBOLS[0], prop::SYMBOLS[1], prop::SYMBOLS[2], prop::SYMBOLS[3], prop::KEYWORDS,
];
/// The keywords rules may give or take: what the engine asks about, then mere marks.
const KEYWORDS: [i32; 16] = [
    91_089,
    CHASE_CANCELLED, SAVED, SAVED_FROM_CHASE, CANNOT_BE_DESTROYED, CANNOT_BE_STUNNED,
    CANNOT_BE_READIED, WITHDRAWN, SCORES_ITSELF, PLAYER_CANNOT_SCORE, 90_520, 90_534, 90_539, 90_567,
    90_717, 91_096,
];
/// Keys of `SetEnv`; 57, 58 and 60 only change the window (R).
const ENVIRONMENT: [i32; 7] = [47, 52, 53, 57, 58, 60, 79];
/// Keys of an action the engine reads, and those that only change how the window shows it.
const ACTION_KEYS: [i32; 15] = [
    key::SORT, key::USES, 3, key::CHANGING, key::AUTOMATIC, key::COST_RULE, key::DURATION, key::EFFECT,
    key::EVENT, key::PART, key::CONDITION, 24, key::GROUP, 90_061, 90_064,
];
const EVENTS: [i32; 31] = [
    0, NO_EVENT, event::EACH, event::LAST_PART, event::STUNNED, event::TURNED_DOWN,
    event::DEFENDER_CHANGED, event::ANSWER, event::DISCARDED, event::DRAWN, event::DISCARDING, event::PAID,
    event::PLAYING, event::READIED, event::ZAPPED, event::BATTLE_ZAPS, event::BATTLE_TRICKS,
    event::DESTROYING, event::DESTROYED, event::BATTLE_STARTED, event::BATTLE_DONE,
    event::ATTACKER_WON, event::DEFENDER_WON, event::HUNTED, event::HUNTING, event::CHASING,
    event::CHASED, event::TIE, event::SCORED, event::BATTLE_OVER, event::BATTLE_OPENS,
];
const AREAS: [i32; 12] = [
    at::TARGET_4, at::ORIGIN, at::ON_ORIGIN,
    at::THIS, at::TARGET_1, at::TARGET_2, at::TARGET_3, at::ON_WHAT, at::CANDIDATE,
    at::ACTIVE_AVATAR, at::OWN_AVATAR, at::SAME_AVATAR,
];
const PILES: [i32; 6] = [pile::REVEALED, pile::IN_PLAY, pile::HAND, pile::FLIPS, pile::DECK, pile::DISCARD];
const TARGETS: [i32; 9] = [
    pile::CHOICE, pile::THIS, pile::TARGET_2, pile::TARGET_3, pile::TARGET_4, pile::CANDIDATE,
    pile::ACTIVE_AVATAR, pile::ORIGIN, pile::ON_WHAT,
];
/// Where `SetEnv` may point; 0 for the ones that only change the window.
const POINTS: [i32; 5] = [0, 1, 2, pile::TARGET_3, pile::TARGET_4];

/// (R) Neither an area nor a target the original's `getNodeTarget` (`100da9d0`) knows.
const NOWHERE: i32 = 90_000;

struct Search<'a> {
    scripts: &'a Scripts,
    card: i32,
    rules: BTreeSet<i32>,
    actions: BTreeSet<i32>,
}

/// Every card of `scripts` the engine can run; none if the rules of a turn are not among them.
pub fn known(scripts: &Scripts) -> BTreeSet<i32> {
    let able = |card: &i32| {
        let mut search = Search { scripts, card: *card, rules: BTreeSet::new(), actions: BTreeSet::new() };
        search.card(*card)
    };
    if !run::TURN.iter().all(|(_, rule)| matches!(scripts.rules.get(rule), Some(Some(_)))) {
        return BTreeSet::new();
    }
    scripts.cards.keys().copied().filter(able).collect()
}

/// A card's name as it is printed.
pub fn name(scripts: &Scripts, card: i32) -> Option<String> {
    match World::printed(scripts, card, prop::NAME)? {
        Value::Text(name) => Some(name.clone()),
        _ => None,
    }
}

impl Search<'_> {
    fn card(&mut self, card: i32) -> bool {
        let scripts = self.scripts;
        let change = match World::printed(scripts, card, prop::COST_CHANGE) {
            None => true,
            Some(Value::Int(rule)) => self.rule(*rule),
            _ => false,
        };
        let lists = [prop::PLAYS, prop::ABILITIES].map(|list| World::printed(scripts, card, list));
        change && NOT_YET.iter().all(|key| World::printed(scripts, card, *key).is_none())
            && lists.into_iter().flatten().all(|list| match list {
                Value::Ints(all) => all.iter().all(|action| self.action(*action)),
                _ => false,
            })
    }

    fn action(&mut self, id: i32) -> bool {
        if !self.actions.insert(id) {
            return true;
        }
        let Some(action) = self.scripts.actions.get(&id) else {
            return false;
        };
        let silent = |(key, value): (&i32, &Value)| {
            ACTION_KEYS.contains(key) || matches!(value, Value::Nothing | Value::Int(0) | Value::Bool(false))
        };
        action.props.iter().all(silent)
            && EVENTS.contains(&setting(action, key::EVENT))
            && [key::CONDITION, key::COST_RULE, key::EFFECT]
                .iter()
                .all(|key| self.rule_of(action, *key))
    }

    fn rule_of(&mut self, action: &Action, key: i32) -> bool {
        match setting(action, key) {
            0 => true,
            id => self.rule(id),
        }
    }

    fn rule(&mut self, id: i32) -> bool {
        if !self.rules.insert(id) {
            return true;
        }
        match self.scripts.rules.get(&id) {
            Some(Some(node)) => self.node(node),
            _ => false,
        }
    }

    fn side(&mut self, side: &Option<Box<Node>>) -> bool {
        side.as_ref().is_none_or(|node| self.node(node))
    }

    fn value(&mut self, value: &Value) -> bool {
        match value {
            Value::Node(node) => self.node(node),
            Value::List(all) => all.iter().all(|one| self.value(one)),
            Value::Map(all) => all.values().all(|one| self.value(one)),
            _ => true,
        }
    }

    fn node(&mut self, node: &Node) -> bool {
        let filters = node.filters.iter().all(|(key, value)| match (key, value) {
            (&(prop::RULE | prop::SECOND_RULE), Value::Int(rule)) => self.rule(*rule),
            (&(prop::RULE | prop::SECOND_RULE), _) => false,
            (key, value) => FILTERS.contains(key) && self.value(value),
        });
        filters
            && self.may_ask(node)
            && self.side(&node.left)
            && self.side(&node.right)
            && node.keys.values().all(|value| self.value(value))
            && match &node.op {
                Op::Repeat | Op::Math(_) | Op::Emit { .. } | Op::HasProp { .. } | Op::LastAction { .. } => true,
                Op::IfThen { condition } => self.side(condition),
                Op::Each { area, .. } => PILES.contains(area),
                Op::Sum { area, key } => PILES.contains(area) && READ.contains(key),
                Op::Pile { pile, compare, .. } => PILES.contains(pile) && [COUNT, LIST].contains(compare),
                Op::Target { pile, other, .. } => {
                    TARGETS.contains(pile) && other.as_ref().is_none_or(|other| self.value(other))
                }
                Op::Macro { id } => {
                    [question::ENEMY, question::LAST_MATCH, question::CAN_PLAY_HERE, question::CAN_HUNT]
                        .contains(id)
                }
                Op::Value { prop, node_prop, value, extra, .. } => {
                    self.value(value)
                        && match (*node_prop, *prop) {
                            // "Extend Claws" names no property and no card: nothing, so no.
                            (0, 0 | 66) => true,
                            (0, prop) => AREAS.contains(&extra[1]) && READ.contains(&prop),
                            (node_prop, _) => [52, 53, 66, 67].contains(&node_prop),
                        }
                }
                Op::SetEnvironment { area, .. } => {
                    POINTS.contains(area) && node.keys.keys().all(|key| ENVIRONMENT.contains(key))
                }
                Op::Move { to, from, node_prop, .. } => {
                    let own = [OWN_DECK, OWN_HAND, CHOSEN_HAND].contains(to);
                    (own || run::slot(*to).is_some())
                        && (*from == pile::THIS || run::slot(*from).is_some())
                        && *node_prop == 50
                }
                Op::Play { area: 1, .. } => true,
                Op::Action { target, prop, .. } => self.does(*target, *prop, &node.keys),
                _ => false,
            }
    }

    /// Of a hand a rule may ask how many cards there are, or a [`HAND_QUESTIONS`] of this card: the
    /// other window cannot answer more.
    fn may_ask(&self, node: &Node) -> bool {
        let (Op::Each { area, .. } | Op::Sum { area, .. } | Op::Pile { pile: area, .. }) = &node.op else {
            return true;
        };
        let filters: Vec<(i32, i32)> = node
            .filters
            .iter()
            .map(|(key, value)| (*key, if let Value::Int(value) = value { *value } else { 0 }))
            .collect();
        *area != pile::HAND
            || filters.iter().all(|one| *one == (prop::KIND, kind::ANY))
            || HAND_QUESTIONS.iter().any(|one| one.asked_by.contains(&self.card) && one.wanted == filters)
    }

    fn does(&mut self, target: i32, name: i32, keys: &Map) -> bool {
        match target {
            // No such place in the original either: it does nothing.
            NOWHERE => true,
            run::FORGET => {
                let this = matches!(keys.get(&47), Some(Value::Int(area)) if AREAS.contains(area));
                this && matches!(keys.get(&88), Some(Value::Int(_)))
            }
            run::IN_ORDER | run::YES_OR_NO => steps(keys).count() > 0,
            run::CHOOSE_TARGET => keys.contains_key(&30),
            run::CHOOSE_SEVERAL => [22, 30, 32].iter().all(|key| keys.contains_key(key)),
            run::DRAW => keys.contains_key(&49) != keys.contains_key(&run::SHUFFLES),
            run::REVEAL => {
                let from = [OWN_DECK, CHOSEN_DECK, CHOSEN_CARD, OWN_DISCARDS, HAND];
                matches!(keys.get(&26), Some(Value::Int(area)) if from.contains(area))
            }
            run::DO_STEP => match keys.get(&34) {
                Some(Value::Int(run::PLAYING | run::HUNTING)) => true,
                Some(Value::Int(run::SCORING)) => [47, 48]
                    .iter()
                    .all(|key| matches!(keys.get(key), Some(Value::Int(area)) if AREAS.contains(area))),
                _ => false,
            },
            run::TELL => told(keys).is_some(),
            target if AREAS.contains(&target) => keys.iter().all(|(key, value)| match *key {
                run::GIVE_ABILITY => matches!(value, Value::Int(action) if self.action(*action)),
                run::GIVE_KEYWORD | run::TAKE_KEYWORD => {
                    matches!(value, Value::Int(keyword) if KEYWORDS.contains(keyword))
                }
                run::ADD | run::SET => READ.contains(&name),
                run::DISCARD => true,
                run::DESTROY | run::BATTLE | run::CHASE => true,
                // Nothing but the window's texts and effects.
                1 | 73 | 83 | 94 => true,
                _ => false,
            }),
            _ => false,
        }
    }
}
