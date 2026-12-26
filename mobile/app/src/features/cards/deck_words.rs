//! The sentences about cards in decks, hands and piles, for [`super::phrases`]. As there, a sentence is read
//! whole or not at all.
use super::{
    phrases::{cards, noun, there},
    rules::COLUMNS,
    words::{Cards, Cost, Do, FIGHTER, Free, ME, Out, Per, Pick, Shape, Space, State, THAT, Who, gem_row},
};
use fr_assets::tcg::Kind;

/// Sentences that only mean something together.
pub fn together(text: &str) -> Option<Vec<Do>> {
    const LOOK: &str = "look at the top two cards of your deck";
    // Counted by what lies beneath the creature in the battle.
    let beneath = |does: Do| Do::Each(Per::BeneathFighter, Box::new(does));
    match text {
        "draw a card, plus two cards for each card beneath your battling creature" => Some(vec![Do::Draw(1), beneath(Do::Draw(2))]),
        "your battling creature gets three extra stars for each card beneath it" => Some(vec![beneath(Do::Stars(3))]),
        "zap an opponent's creature, plus an extra creature for each card beneath your battling creature" => {
            let zap = Do::Zap(Who { state: Some(State::Ready), ..Who::new(Pick::One, false) });
            Some(vec![zap.clone(), beneath(Do::Several { most: 1, fewer: false, does: Box::new(zap) })])
        }
        "look at the top card of your deck. then either put it back or put it in your discard pile" => Some(vec![Do::Weigh]),
        "look at your opponent's hand. put any card from there on top of your opponent's deck" => Some(vec![Do::Meddle]),
        "reveal a resource from your hand, then put it on top of your deck" => {
            let tool = Cards { kind: Some(Kind::Resource), ..Cards::default() };
            Some(vec![Do::Price(vec![Cost::Reveal(tool)], vec![Do::ThatOnDeck])])
        }
        text if text.starts_with(LOOK) => match &text[LOOK.len()..] {
            ", then put them back in any order" => Some(vec![Do::Arrange(2)]),
            " (or four cards, if your hero is battling) and put them back in any order" => {
                Some(vec![Do::If(there("your hero is battling")?, vec![Do::Arrange(4)], vec![Do::Arrange(2)])])
            }
            _ => None,
        },
        "if you have an empty space, flip a card. if it's a creature, play it into that space for free. at the end of the turn, destroy it" => {
            let cards = Cards { kind: Some(Kind::Creature), ..Cards::default() };
            let free = Free { out: Out::Turned, cards, space: Space::Empty, most: 1, may: false, doomed: true };
            Some(vec![Do::IfSpace(vec![Do::TurnUp(1), Do::PlayFree(free)], Vec::new())])
        }
        "move me (or swap me with an ally, if there are no empty spaces)" => {
            Some(vec![Do::IfSpace(vec![Do::Move(ME)], vec![Do::Swap(ME, Who { others: true, ..Who::new(Pick::One, true) })])])
        }
        "ready one of your zapped creatures or two of your zapped chugawug creatures" => {
            // The first is one of all; a second only beside a first Chugawug.
            let zapped = Who { state: Some(State::Zapped), ..Who::new(Pick::One, true) };
            let sort = noun("one of your chugawug creatures")?.sort;
            let second = Do::Several { most: 1, fewer: true, does: Box::new(Do::Ready(Who { sort, besides: true, ..zapped })) };
            let then = vec![Do::Ready(THAT), Do::If(Who { sort, ..THAT }, vec![second], Vec::new())];
            Some(vec![Do::Choose(zapped, then)])
        }
        _ => None,
    }
}

/// `take a [chaos] creature from your discard pile and play it into an empty space for free`.
fn free(text: &str) -> Option<Free> {
    let (may, text) = match text.strip_prefix("maybe ") {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (out, rest) = match text.strip_prefix("take ") {
        Some(rest) => (Out::Discard, rest.replacen(" from your discard pile and play it ", " ", 1)),
        None => (Out::Hand, text.strip_prefix("play ")?.to_owned()),
    };
    if out == Out::Discard && !text.contains(" from your discard pile and play it ") {
        return None;
    }
    const SPACES: [(&str, Space); 4] = [
        (" into an empty space for free", Space::Empty),
        (" into another empty space for free", Space::Other),
        (" into the same space for free", Space::Same),
        (" for free", Space::Any),
    ];
    let (what, space) = SPACES.iter().find_map(|(ending, space)| Some((rest.strip_suffix(ending)?, *space)))?;
    let (what, fewer) = match what.strip_prefix("up to ") {
        Some(rest) => (rest, true),
        None => (what, false),
    };
    let (cards, most) = cards(what)?;
    (cards.kind == Some(Kind::Creature)).then_some(Free { out, cards, space, most, may: may || fewer, doomed: false })
}

pub fn sentence(text: &str) -> Option<Vec<Do>> {
    if let Some(free) = free(text) {
        return Some(vec![Do::PlayFree(free)]);
    }
    if let Some(rest) = text.strip_prefix("put any card that you flipped with [") {
        let gems = gem_row(rest.strip_suffix("] in your hand")?)?;
        return Some(vec![Do::TakeTurned(Cards { gems, ..Cards::default() })]);
    }
    if let Some(whom) = text.strip_prefix("flip an extra card for ") {
        return Some(vec![Do::FlipFor(noun(whom)?)]);
    }
    // What is offered and not free of doubt is asked for.
    if let Some(offered) = text.strip_prefix("maybe ") {
        return Some(match offered {
            "score any or all of my allies" => {
                let ally = Who { others: true, ..Who::new(Pick::One, true) };
                vec![Do::Several { most: COLUMNS as i32, fewer: true, does: Box::new(Do::ScoreIt(ally)) }]
            }
            "put that card in any of your score piles" => vec![Do::RepileThat],
            offered => vec![Do::May(Vec::new(), sentence(offered)?)],
        });
    }
    let shape = Shape::of(text);
    Some(match shape.text.as_str() {
        "look at the top card of any deck" => vec![Do::Peek],
        "put any card from your hand on top of your deck" | "put a card from your hand on top of your deck" => {
            vec![Do::OnDeck(Cards::default(), 1, false)]
        }
        "put any number of cards from your hand on top of your deck" => vec![Do::OnDeck(Cards::default(), i32::MAX, true)],
        // The one that was shown as the price.
        "put it on top of your deck" | "put that resource on top of your deck" => vec![Do::ThatOnDeck],
        "swap me with one of my allies" => vec![Do::Swap(ME, Who { others: true, ..Who::new(Pick::One, true) })],
        "swap me with that ally" => vec![Do::Swap(ME, THAT)],
        "swap that creature with one of your other @ creatures" => {
            vec![Do::Swap(THAT, Who { sort: shape.sorts.first().copied(), besides: true, ..Who::new(Pick::One, true) })]
        }
        "swap # of your opponent's creatures" => vec![Do::Swap(Who::new(Pick::One, false), Who::new(Pick::One, false))],
        "swap # of your creatures" => vec![Do::Swap(Who::new(Pick::One, true), Who::new(Pick::One, true))],
        "put it face down beneath me" => vec![Do::Tuck],
        "put a creature or resource card from your hand face down beneath me" => {
            vec![Do::Bury(Cards { but: Some(Kind::Trick), ..Cards::default() })]
        }
        "put a card from your hand beneath one of your @ creatures" => {
            let stacker = Who { sort: shape.sorts.first().copied(), ..Who::new(Pick::One, true) };
            vec![Do::Choose(stacker, vec![Do::Bury(Cards::default())])]
        }
        "score me" => vec![Do::ScoreIt(ME)],
        "score your attacking creature" => vec![Do::ScoreIt(Who { attacking: Some(true), ..FIGHTER })],
        "move a scored card to one of its owner's other score piles" => vec![Do::Repile(false)],
        "move one of your scored cards to one of your other score piles" => vec![Do::Repile(true)],
        "flip a card" => vec![Do::TurnUp(1)],
        "flip # cards" => vec![Do::TurnUp(*shape.numbers.first()?)],
        "flip a card and put it in your hand" => vec![Do::TurnUp(1), Do::TakeTurned(Cards::default())],
        "put all the creatures you flipped in your hand" => {
            vec![Do::TakeTurned(Cards { kind: Some(Kind::Creature), ..Cards::default() })]
        }
        "change each gem on all cards you flip in the battle to [r]" => vec![Do::AllRed],
        "destroy a random face-down card in your inventory and play a resource" => vec![Do::BreakClosed, Do::PlayResource],
        _ => return None,
    })
}

/// `if <condition>, <does>`, where the condition is about flipped cards.
pub fn conditional(condition: &str, does: &[Do]) -> Option<Do> {
    if let Some(what) = condition.strip_prefix("you flipped ") {
        let wanted = match what.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            Some(inside) => Cards { gems: gem_row(inside)?, ..Cards::default() },
            None => cards(what)?.0,
        };
        return Some(Do::IfTurned(wanted, does.to_vec()));
    }
    let shape = Shape::of(condition);
    let count = *shape.numbers.first()?;
    match (shape.text.as_str(), does) {
        ("it had at least # gems", _) => Some(Do::IfTurned(Cards { many: count, ..Cards::default() }, does.to_vec())),
        // It is scored for the creature in the battle, wherever the card itself stands.
        ("you flip # gems in the battle", [Do::Score(scored)]) => Some(Do::IfGems(count, vec![Do::ScoreHere(*scored)])),
        _ => None,
    }
}

/// `[rr] you flip`, after "for each".
pub fn per(text: &str) -> Option<Per> {
    match text {
        "card beneath me" | "card beneath them" => return Some(Per::Beneath),
        "of your stacked cards" => return Some(Per::Stacked),
        _ => {}
    }
    let row = [" you flipped", " you flip", " flipped"].iter().find_map(|ending| text.strip_suffix(ending))?;
    gem_row(row.strip_prefix('[')?.strip_suffix(']')?).map(Per::Flipped)
}
