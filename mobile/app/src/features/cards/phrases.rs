//! The rarer sentences of the cards, for [`super::words`]: what is counted, what is asked, what only
//! follows a battle won by much. As there, a sentence is read whole or not at all. (R) marks what the
//! text leaves open.
use super::{deck_words, instead, laws};
use super::words::{
    Ability, Better, Cards, Cost, Do, FIGHTER, Happening, ITEM, ME, Per, Pick, RIVAL, Shape, Sort, State, THAT, Trait, When, Who,
    Whose, sentence_of, sentences, who,
};
use fr_assets::tcg::Kind;

const HERO: Who = Who { sort: Some(Sort::Hero), ..Who::new(Pick::One, true) };

pub fn noun(text: &str) -> Option<Who> {
    let shape = Shape::of(text);
    who(&shape.text, &shape)
}

/// `you play a trick while i'm battling, draw a card`, after its "when".
pub fn event(line: &str) -> Option<Ability> {
    let line = line.replacen("you play me you may", "you play me, you may", 1);
    let (mut what, mut then) = line.split_once(", ")?;
    let mut only = Vec::new();
    let mut margin = 0;
    if let Some((rest, count)) = what.strip_suffix(" or more").and_then(|rest| rest.split_once(" by ")) {
        (what, margin) = (rest, count.parse().ok()?);
    }
    for (words, attacking) in [(" while i'm battling", None), (" while i'm attacking", Some(true))] {
        if let Some(rest) = what.strip_suffix(words) {
            only.push(Who { battling: Some(true), attacking, ..ME });
            what = rest;
        }
    }
    if let Some(attack) = what.strip_prefix("i'm attacked by a foe with ").and_then(|rest| rest.strip_suffix(" attack or less")) {
        only.push(Who { most_attack: Some(attack.parse().ok()?), ..Who::new(Pick::Foe, false) });
        what = "i'm attacked";
    }
    if let Some(rest) = then.strip_prefix("if i'm zapped, ") {
        only.push(Who { state: Some(State::Zapped), ..ME });
        then = rest;
    }
    let (happening, who) = super::words::event(what)?;
    // "It" is then the other card, not the one with the text.
    let then = if who.pick == Pick::Me && happening != Happening::Chases {
        then.to_owned()
    } else {
        let foe = "the foe of that creature";
        then.replace("that foe", "that creature").replace(" its foe", &format!(" {foe}")).replace("ready it", "ready that creature")
    };
    let does = sentences(&then, ME)?;
    Some(Ability { margin, only, ..Ability::new(When::Event(happening, who), does) })
}

/// Sentences that only mean something together.
pub fn together(text: &str, it: Who) -> Option<Vec<Do>> {
    if let Some(does) = deck_words::together(text) {
        return Some(does);
    }
    if let Some((if_so, then)) = text.split_once("if you do, ") {
        // "If it wins the battle, you may ... If you do, ...": all of it hangs on the win.
        if let Some((condition, _)) = if_so.split_once(", ").filter(|(start, _)| start.starts_with("if ")) {
            let rest = &text[condition.len() + 2..];
            return conditional(condition.strip_prefix("if ")?, sentences(rest, it)?);
        }
        let price = if_so.strip_prefix("you may ")?.trim().trim_end_matches('.');
        return Some(vec![Do::May(price.split(" and ").map(cost).collect::<Option<_>>()?, sentences(then, it)?)]);
    }
    // What costs the player something of the own is asked for.
    if let Some(rest) = text.strip_prefix("you may ") {
        let (first, rest) = rest.split_once(". ").unwrap_or((rest, ""));
        let asked = match first {
            "move me" => Do::May(Vec::new(), vec![Do::Move(ME)]),
            // A stunned foe can be hunted past, but no longer be attacked.
            "stun my foe" => Do::May(Vec::new(), vec![Do::Stun(noun("my foe")?)]),
            "put me in your hand" => Do::May(Vec::new(), vec![Do::Return(ME)]),
            _ => Do::May(vec![cost(first)?], Vec::new()),
        };
        let mut does = vec![asked];
        if !rest.is_empty() {
            does.extend(sentences(rest, it)?);
        }
        return Some(does);
    }
    if let Some(rest) = text.strip_prefix("discard ") {
        let (most, then) = match rest.strip_prefix("any number of cards. ") {
            Some(then) => (i32::MAX, then.strip_suffix(" for each card you discarded")?),
            None => {
                let (most, then) = rest.strip_prefix("up to ")?.split_once(" cards, then ")?;
                (*Shape::of(most).numbers.first()?, then)
            }
        };
        let (does, more) = match then.strip_prefix("draw that many cards") {
            Some("") => (Do::Draw(1), None),
            Some(", plus one") => (Do::Draw(1), Some(Do::Draw(1))),
            Some(_) => return None,
            None => (one(then, it)?, None),
        };
        return Some([Some(Do::Exchange { most, given: 0, does: Box::new(does) }), more].into_iter().flatten().collect());
    }
    if let Some((first, better)) = text.split_once(". if it has at least three cards in its score pile, it gets ") {
        return Some(vec![or(one(first, it)?, Better::Pile(3), better.strip_suffix(" instead")?)?]);
    }
    if let Some(rest) = text.strip_prefix("choose ") {
        let (chosen, then) = rest.split_once(". ")?;
        if chosen == "one of your resources" {
            return Some(vec![Do::ChooseResource(sentences(then, THAT)?)]);
        }
        // "One of your attacking creature's allies": only with such a creature.
        let allies = [("'s ready allies", Some(State::Ready)), ("'s allies", None)];
        if let Some((whose, state)) = allies.into_iter().find_map(|(ending, state)| Some((chosen.strip_suffix(ending)?, state))) {
            let ally = Who { others: true, battling: Some(false), state, ..Who::new(Pick::One, true) };
            return Some(vec![Do::If(noun(whose.strip_prefix("one of ")?)?, vec![Do::Choose(ally, sentences(then, THAT)?)], Vec::new())]);
        }
        return Some(match then {
            "put that foe in its owner's hand" => vec![Do::Return(noun(chosen)?)],
            "its foe attacks" => vec![Do::FoeOf(noun(chosen)?)],
            "zap those creatures and destroy their foes, then turn me face down" => {
                vec![several(chosen.strip_prefix("up to two of ")?, true, &Do::Strike)?, Do::TurnMe]
            }
            _ => return None,
        });
    }
    if let Some(rest) = text.strip_prefix("reveal a random face-down card in your inventory, then turn me face down. if you reveal a ") {
        let sort = Shape::of(rest.strip_suffix(" resource, turn it face up")?);
        // The own card is still open while the other is picked.
        return Some(vec![Do::Reveal(*sort.sorts.first()?), Do::TurnMe]);
    }
    None
}

fn one(text: &str, it: Who) -> Option<Do> {
    let mut does = sentence_of(text, it).or_else(|| sentence(text, it))?;
    if does.len() == 1 { does.pop() } else { None }
}

fn several(rest: &str, fewer: bool, does: &dyn Fn(Who) -> Do) -> Option<Do> {
    Some(Do::Several { most: 2, fewer, does: Box::new(does(noun(&format!("one of {rest}"))?)) })
}

/// What is paid for "if you do".
pub fn cost(text: &str) -> Option<Cost> {
    Some(match text {
        "turn me face down" | "turn me over" => Cost::TurnMe,
        "zap me" => Cost::ZapMe,
        "destroy me" => Cost::DestroyMe,
        "discard a card" => Cost::Discard(1),
        "pay an extra coin" => Cost::Coins(1),
        "pay 2 extra coins" => Cost::Coins(2),
        "turn one of your resources face down" => Cost::TurnResource,
        text if instead::cost(text).is_some() => instead::cost(text)?,
        text => match text.split_once(' ')? {
            ("zap", rest) => Cost::Zap(single(rest)?),
            ("destroy", rest) if !rest.contains("opponent") => Cost::Destroy(single(rest)?),
            ("choose", rest) => Cost::Name(single(rest)?),
            ("reveal", rest) => Cost::Reveal(cards(rest.strip_suffix(" from your hand").unwrap_or(rest))?.0),
            ("discard", rest) => {
                let (cards, count) = cards(rest)?;
                Cost::Give(cards, count)
            }
            _ => return None,
        },
    })
}

/// "One of ...": not all of them.
fn single(text: &str) -> Option<Who> {
    noun(text).filter(|who| who.pick != Pick::All)
}

/// `two [order] cards`, `a trick`, `a forest troll`, `a cost 1 or 2 creature`: which, and how many.
pub fn cards(text: &str) -> Option<(Cards, i32)> {
    let shape = Shape::of(text);
    let mut numbers = shape.numbers.iter().copied();
    let (count, rest) = match shape.text.strip_prefix("a ") {
        Some(rest) => (1, rest),
        None => (numbers.next()?, shape.text.strip_prefix("# ")?),
    };
    let (cost, rest) = if let Some(rest) = rest.strip_prefix("cost # or # ") {
        (Some((numbers.next()?, numbers.next()?)), rest)
    } else if let Some(rest) = rest.strip_prefix("cost # ") {
        let cost = numbers.next()?;
        (Some((cost, cost)), rest)
    } else {
        (None, rest)
    };
    let (sort, rest) = match rest.strip_prefix('@') {
        Some(rest) => (shape.sorts.first().copied(), rest.trim_start()),
        None => (None, rest),
    };
    let kind = match rest.strip_suffix('s').unwrap_or(rest) {
        "creature" => Some(Kind::Creature),
        "trick" => Some(Kind::Trick),
        "resource" => Some(Kind::Resource),
        "card" => None,
        // "A Forest Troll" is a creature.
        "" if matches!(sort, Some(Sort::Folk(_))) => Some(Kind::Creature),
        _ => return None,
    };
    Some((Cards { kind, sort, cost, ..Cards::default() }, count))
}

/// `add my attack and defense to my battling ally`, after its "add".
fn add(text: &str) -> Option<Vec<Do>> {
    if text == "your defending creature's cost to its defense" {
        let who = Who { attacking: Some(false), ..FIGHTER };
        return Some(vec![strength(who, Whose::Own, Trait::Cost, false, false)]);
    }
    let (text, turn) = match text.strip_suffix(" until the end of the turn") {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let (given, to) = text.split_once(" to ")?;
    // "My attacking ally's attack", "the defense of your defending creature": gems have to go somewhere.
    if let Some(whose) = given.strip_suffix(" gems") {
        let (who, defense) = match to {
            "my attack" => (ME, false),
            to => match (to.strip_suffix("'s attack"), to.strip_prefix("the defense of ")) {
                (Some(who), _) => (noun(who)?, false),
                (_, Some(who)) => (noun(who)?, true),
                _ => return None,
            },
        };
        return (whose == "its").then(|| vec![strength(who, Whose::Thats, Trait::Gems, defense, turn)]);
    }
    let (what, of) = match given.strip_prefix("the ") {
        Some(rest) => rest.split_once(" of ")?,
        None => match given.split_once(' ')? {
            ("that", rest) => (rest.strip_prefix("creature's ")?, "that creature"),
            (whose, what) => (what, whose),
        },
    };
    let (whose, chosen) = match of {
        "my" => (Whose::Mine, None),
        "its" | "that creature" | "that ally" => (Whose::Thats, None),
        "one of its allies" | "one of your allies" => {
            (Whose::Thats, Some(Who { others: true, battling: Some(false), ..Who::new(Pick::One, true) }))
        }
        _ => return None,
    };
    let mut who = noun(to)?;
    if who.others && who.pick == Pick::All {
        who = Who { others: false, besides: true, ..who };
    }
    let does = match what {
        "attack" => vec![strength(who, whose, Trait::Attack, false, turn)],
        "defense" => vec![strength(who, whose, Trait::Defense, true, turn)],
        "attack and defense" => {
            vec![strength(who, whose, Trait::Attack, false, turn), strength(who, whose, Trait::Defense, true, turn)]
        }
        _ => return None,
    };
    Some(match chosen {
        Some(ally) => vec![Do::Choose(ally, does)],
        None => does,
    })
}

/// So much more attack, or defense, as another card has of something.
fn strength(who: Who, whose: Whose, what: Trait, defense: bool, turn: bool) -> Do {
    let defense = defense || what == Trait::Cost;
    Do::Buff { who, attack: i32::from(!defense), defense: i32::from(defense), per: Per::Its(whose, what), better: None, turn }
}

/// `if <condition>, <does>`.
fn conditional(condition: &str, does: Vec<Do>) -> Option<Vec<Do>> {
    if let Some((wins, count)) = condition.strip_suffix(" or more").and_then(|rest| rest.split_once(" by ")) {
        let subject = wins.strip_suffix(" the battle").unwrap_or(wins).strip_suffix(" wins")?;
        let by = Do::IfWinsBy(count.parse().ok()?, does);
        return Some(vec![if subject == "it" { by } else { Do::If(noun(subject)?, vec![by], Vec::new()) }]);
    }
    if let Some(found) = deck_words::conditional(condition, &does) {
        return Some(vec![found]);
    }
    if condition == "you have at least two items in play" {
        return Some(vec![Do::IfMany(Per::Resource(Some(ITEM)), 2, does)]);
    }
    Some(vec![match condition {
        "it wins" | "it wins the battle" | "your battling creature wins the battle" => Do::IfWins(does),
        "its defense is less than your creature's attack" => Do::If(Who { outdone: true, ..THAT }, does, Vec::new()),
        _ => Do::If(there(condition)?, does, Vec::new()),
    }])
}

/// Who must be there.
pub fn there(condition: &str) -> Option<Who> {
    if condition == "you have a hero in play" {
        return Some(HERO);
    }
    if let Some(zapped) = condition.strip_prefix("you zapped a ") {
        let zapped = noun(&format!("a {zapped}"))?;
        return Some(Who { sort: zapped.sort, ..THAT });
    }
    let subject = condition.strip_suffix(" is battling").or_else(|| condition.strip_suffix(" was battling"))?;
    let found = noun(subject)?;
    (found.pick == Pick::Fighter).then_some(found)
}

/// The bonus that `does` gives is this one instead when `better` holds.
fn or(does: Do, better: Better, amount: &str) -> Option<Do> {
    let Do::Buff { who, attack, defense, per: Per::Once, better: None, turn } = does else { return None };
    let Some(Do::Buff { attack: a, defense: d, .. }) = sentence_of(amount, FIGHTER)?.pop() else { return None };
    Some(Do::Buff { who, attack, defense, per: Per::Once, better: Some((better, a, d)), turn })
}

/// What follows "for each".
fn per(text: &str) -> Option<Per> {
    let all = |who: Who| Some(Per::Creatures(Who { pick: Pick::All, ..who }));
    Some(match text {
        "trick you play" | "trick you play while i'm attacking" => Per::Tricks { after: false },
        "trick you play after me during the battle" => Per::Tricks { after: true },
        "card in your hand" => Per::Hand(true),
        "card in your opponent's hand" => Per::Hand(false),
        "resource in your discard pile" => Per::Discarded(Kind::Resource),
        "creature you have in play" => return all(Who::new(Pick::All, true)),
        // (R) Of both sides, as nobody is named.
        "zapped creature" => return all(Who { state: Some(State::Zapped), anyone: true, ..Who::new(Pick::All, true) }),
        "ally next to it" => return all(Who { next_to: true, others: true, ..Who::new(Pick::All, true) }),
        text => {
            if let Some(flipped) = deck_words::per(text) {
                return Some(flipped);
            }
            let shape = Shape::of(text);
            let sort = shape.sorts.first().copied();
            match shape.text.as_str() {
                "@ you have in play" | "of your @ in play" if sort == Some(ITEM) => Per::Resource(sort),
                "@ you have in play" => return all(Who { sort: Some(sort?), ..Who::new(Pick::All, true) }),
                // (R) Of both sides.
                "@ in play" => return all(Who { sort: Some(sort?), anyone: true, ..Who::new(Pick::All, true) }),
                other => {
                    let whom = other.strip_prefix("of ").unwrap_or(other);
                    let (whom, alone) = match whom.strip_suffix(" that has no foe") {
                        Some(rest) => (rest, true),
                        None => (whom, false),
                    };
                    let found = who(whom, &shape)?;
                    // Neither may be asked for by its strength: that may count these again.
                    if found.weaker || found.most_defense.is_some() || found.frail.is_some() || matches!(found.pick, Pick::Me | Pick::Foe) {
                        return None;
                    }
                    return all(Who { alone, ..found });
                }
            }
        }
    })
}

pub fn sentence(text: &str, it: Who) -> Option<Vec<Do>> {
    // The same in other words, and three slips of the pen.
    const SAME: [(&str, &str); 8] = [
        ("gems in this battle", "gems in the battle"),
        ("during this battle", "during the battle"),
        ("at the end of this battle", "at the end of the battle"),
        ("creature card from", "creature from"),
        ("put it into your hand", "put it in your hand"),
        ("destroy my foe it its", "destroy my foe if its"),
        ("your creatures foe", "your creature's foe"),
        ("ready and move it", "ready it and move it"),
    ];
    let mut other = text.to_owned();
    for (from, to) in SAME {
        other = other.replace(from, to);
    }
    if other != text {
        return sentence_of(&other, it).or_else(|| sentence(&other, it));
    }
    if let Some((condition, rest)) = text.strip_prefix("if ").and_then(|rest| rest.split_once(", ")) {
        return conditional(condition, sentences(rest, it)?);
    }
    if let Some(rest) = text.strip_prefix("at the end of the battle, ") {
        return Some(vec![Do::After(sentences(rest, it)?)]);
    }
    if let Some(rest) = text.strip_prefix("the winner of the battle ") {
        let rest = rest.replacen("draws", "draw", 1).replacen("scores", "score", 1);
        return Some(vec![Do::Winner(sentences(&rest, it)?)]);
    }
    if let Some(does) = deck_words::sentence(text).or_else(|| laws::sentence(text)) {
        return Some(does);
    }
    if let Some(rest) = text.strip_prefix("add ") {
        return add(rest);
    }
    if let Some(whose) = text.strip_prefix("reverse ").and_then(|rest| rest.strip_suffix("'s attack and defense")) {
        return Some(vec![Do::Reverse(noun(&whose.replace("your creature", "your battling creature"))?)]);
    }
    let shape = Shape::of(text);
    let count = shape.numbers.first().copied();
    match shape.text.as_str() {
        "its foe attacks" => return Some(vec![Do::FoeOf(THAT)]),
        "turn it face down" if it == THAT => return Some(vec![Do::TurnThat]),
        "put that ally in your hand" | "put that creature in your hand" => return Some(vec![Do::Return(THAT)]),
        "score that creature" => return Some(vec![Do::ScoreIt(THAT)]),
        "destroy an opponent's creature and an opponent's scored card" => {
            return Some(vec![Do::Destroy(Who::new(Pick::One, false)), Do::Rob(1)]);
        }
        "end the battle" => return Some(vec![Do::EndBattle]),
        "gain a star" | "you get an extra star" => return Some(vec![Do::Stars(1)]),
        "you get # extra stars" => return Some(vec![Do::Stars(count?)]),
        "each card in your inventory provides an extra coin and star" => return Some(vec![Do::Rich]),
        "turn one of your opponent's resources face down" => return Some(vec![Do::TurnResource]),
        "destroy an opponent's scored card in its column" | "destroy an opponent's scored card in that creature's column" => {
            return Some(vec![Do::RobHere]);
        }
        "draw a number of cards equal to that creature's cost" => {
            return Some(vec![Do::Each(Per::Its(Whose::Thats, Trait::Cost), Box::new(Do::Draw(1)))]);
        }
        "gain a number of coins equal to its cost" => {
            return Some(vec![Do::Each(Per::Its(Whose::Thats, Trait::Cost), Box::new(Do::Coins(1)))]);
        }
        "that creature gets +# defense while i'm zapped" => return Some(vec![Do::Lend(THAT, count?)]),
        "all my allies get +# defense until you ready me" => {
            return Some(vec![Do::Lend(Who { others: true, ..Who::new(Pick::All, true) }, count?)]);
        }
        "take a cost # creature from your discard pile and put it in your hand" => {
            return Some(vec![Do::Fetch(Some(Kind::Creature), Some((count?, count?)))]);
        }
        "take a cost # or # creature from your discard pile and put it in your hand" => {
            return Some(vec![Do::Fetch(Some(Kind::Creature), Some((count?, *shape.numbers.get(1)?)))]);
        }
        _ => {}
    }
    if let Some((usual, better)) = text.strip_suffix(')').and_then(|rest| rest.split_once(" (or ")) {
        let (what, condition) = better.split_once(", if ").or_else(|| better.split_once(" if "))?;
        let who = there(condition)?;
        let usual = one(usual, it)?;
        return Some(vec![match usual {
            Do::Buff { .. } if who == HERO => or(usual, Better::HeroInPlay, what)?,
            Do::Draw(_) => Do::If(who, vec![Do::Draw(*Shape::of(what.strip_suffix(" cards")?).numbers.first()?)], vec![usual]),
            Do::Rob(1) if what == "two opponent's scored cards" => Do::If(who, vec![Do::Rob(2)], vec![usual]),
            Do::TurnResource if what == "turn two face down" => Do::If(who, vec![Do::TurnResource; 2], vec![usual]),
            _ => return None,
        }]);
    }
    if let Some(rest) = text.strip_suffix(" while you have a hero in play") {
        let Do::Buff { who, attack, defense, per: Per::Once, better: None, turn } = one(rest, it)? else { return None };
        return Some(vec![Do::Buff { who, attack: 0, defense: 0, per: Per::Once, better: Some((Better::HeroInPlay, attack, defense)), turn }]);
    }
    if let Some(counted) = counted(text, it) {
        return Some(counted);
    }
    for (words, fewer) in [("up to two of ", true), ("two of ", false)] {
        if let Some((start, rest)) = text.split_once(words) {
            if let Some(rest) = rest.strip_suffix(" hunt without zapping").filter(|_| start.is_empty()) {
                return Some(vec![several(rest, fewer, &Do::Hunt)?]);
            }
            if start == "stun " {
                return Some(vec![several(rest, fewer, &Do::Stun)?]);
            }
        }
    }
    // "Stun that creature and turn me face down", "stun your battling creature and its foe".
    let (first, second) = text.split_once(" and ")?;
    let mut does = sentence_of(first, it).or_else(|| sentence(first, it))?;
    let verb = first.split_once(' ')?.0;
    let same = || (second == "its foe").then(|| sentence_of(&format!("{verb} {second}"), it)).flatten();
    // Of no other creature the foe either.
    if second == "its foe"
        && let [Do::Stun(who @ Who { pick: Pick::Fighter, sort: Some(_), .. })] = does[..]
    {
        does.extend(same()?);
        return Some(vec![Do::If(who, does, Vec::new())]);
    }
    does.extend(same().or_else(|| sentence_of(second, it)).or_else(|| sentence(second, it))?);
    Some(does)
}

/// Something `for each ...`, before or after what is done.
fn counted(text: &str, it: Who) -> Option<Vec<Do>> {
    let (does, each) = match text.strip_prefix("for each ") {
        Some(rest) => {
            let (each, does) = rest.split_once(", ")?;
            (does, each)
        }
        None => text.split_once(" for each ")?,
    };
    // "... (and an extra coin for each of my Robgoblin allies)".
    let (each, more) = match each.strip_suffix(')').and_then(|rest| rest.split_once(" (and an extra coin for each ")) {
        Some((each, more)) => (each, Some(more)),
        None => (each, None),
    };
    let per_each = per(each)?;
    let first = match one(does, it)? {
        Do::Buff { who, attack, defense, per: Per::Once, better: None, turn } => {
            // As long as the card attacks, if that is said.
            let who = if each.ends_with(" while i'm attacking") { Who { attacking: Some(true), ..who } } else { who };
            Do::Buff { who, attack, defense, per: per_each, better: None, turn }
        }
        does @ (Do::Draw(_) | Do::Score(_) | Do::Coins(_)) => Do::Each(per_each, Box::new(does)),
        does @ (Do::Stun(Who { pick: Pick::One, .. }) | Do::Ready(Who { pick: Pick::One, .. })) => {
            Do::Each(per_each, Box::new(Do::Several { most: 1, fewer: false, does: Box::new(does) }))
        }
        _ => return None,
    };
    let mut all = vec![first];
    if let Some(more) = more {
        all.push(Do::Each(per(more)?, Box::new(Do::Coins(1))));
    }
    Some(all)
}

/// Creatures by where they stand and what they cost, in the words of [`Shape`].
pub fn which(text: &str, shape: &Shape) -> Option<Who> {
    for ending in [" next to its foe", " next to my foe", " next to your creature's foe", " next to the foe of that creature"] {
        if let Some(rest) = text.strip_suffix(ending) {
            return Some(Who { next_to: true, ..who(rest, shape)? });
        }
    }
    if let Some(rest) = text.strip_suffix(" who isn't battling") {
        return Some(Who { battling: Some(false), ..who(rest, shape)? });
    }
    if let Some(rest) = text.strip_suffix(" with # or less attack or defense") {
        return Some(Who { frail: shape.numbers.last().copied(), ..who(rest, shape)? });
    }
    if let Some((before, after)) = text.split_once("cost # ") {
        let cost = *shape.numbers.first()?;
        return Some(Who { cost: Some((cost, cost)), ..who(&format!("{before}{after}"), shape)? });
    }
    // Of nobody in particular: of both sides.
    if let Some(rest) = text.strip_prefix("all ")
        && ["zapped ", "ready ", "stunned "].iter().any(|state| rest.starts_with(state))
    {
        return Some(Who { anyone: true, ..who(&format!("all your {rest}"), shape)? });
    }
    // "The foe of my creature" by another name.
    (text == "your battling creature's foe").then_some(RIVAL)
}
