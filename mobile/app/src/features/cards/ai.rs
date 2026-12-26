//! The opponent: it tries every move on a copy of the duel and takes the one after which the table
//! looks best. It counts hands and decks but never looks at the cards in them, nor at what a flip
//! will show. (R) All its weights; the game's own opponent is not read.
use super::rules::{Act, COLUMNS, Duel, Id, Stage};
use fr_assets::tcg::Kind;

const SCORED: f32 = 10.0;
const IN_HAND: f32 = 1.2;
const COIN: f32 = 2.0;
/// A creature that nobody stands in the way of.
const FREE_WAY: f32 = 3.0;
const READY: f32 = 1.0;
/// Less than this is not worth a move.
const LEAST: f32 = 0.1;
/// (R) It gives up to so many cards away for something that is counted by them.
const MOST_GIVEN: i32 = 2;
/// Questions that follow a move and are answered before it is judged.
const AHEAD: u32 = 2;
/// More moves than any turn has; then it ends the turn, so no loop of a card stops the duel.
const MOST_MOVES: u32 = 60;

/// What `side` does now; `None` when it is not its move. `moves`: how many it has made this turn.
pub fn choose(duel: &Duel, side: usize, moves: u32) -> Option<Act> {
    if duel.next() != Some(side) {
        return None;
    }
    let acts = duel.acts(side);
    let has = |act: Act| acts.contains(&act).then_some(act);
    if duel.stage == Stage::Hands {
        // Without a cheap creature the first turns are lost.
        let cheap = |id: &Id| {
            let card = &duel.known(*id).card;
            card.kind == Kind::Creature && card.cost <= 2
        };
        return Some(if duel.sides[side].hand.iter().any(cheap) { Act::Keep } else { Act::Redraw });
    }
    if let Some(settle) = has(Act::Settle) {
        return Some(settle);
    }
    if let Some(ask) = &duel.ask {
        // A card to give away has no place on the table to judge it by.
        if ask.gives() {
            if ask.optional && (ask.endless() || ask.given() >= MOST_GIVEN) {
                return Some(Act::Choose(None));
            }
            let worst = ask.from.iter().max_by(|a, b| spare(duel, side, **a).total_cmp(&spare(duel, side, **b)));
            return worst.map(|id| Act::Choose(Some(*id)));
        }
    }
    let stop = has(Act::Pass).or(has(Act::End));
    if moves > MOST_MOVES && stop.is_some() {
        return stop;
    }
    let places = acts.iter().filter_map(|act| match act {
        Act::Place(id) => Some((*act, spare(duel, side, *id))),
        _ => None,
    });
    if let Some((place, _)) = places.max_by(|a, b| a.1.total_cmp(&b.1)) {
        return Some(place);
    }
    let now = value(duel, side);
    let mut best: Option<(Act, f32)> = None;
    for act in acts {
        // Passing would flip the cards on the copy: that is looking into the decks.
        if matches!(act, Act::Pass | Act::End | Act::Go) {
            continue;
        }
        let mut copy = duel.clone();
        copy.blind();
        if copy.act(side, act).is_err() {
            continue;
        }
        let gain = outcome(&copy, side, AHEAD) - now;
        if best.is_none_or(|(_, most)| gain > most) {
            best = Some((act, gain));
        }
    }
    match (best, stop) {
        (Some((act, gain)), Some(_)) if gain > LEAST => Some(act),
        (_, Some(stop)) => Some(stop),
        // It has to choose something.
        (best, None) => best.map(|(act, _)| act),
    }
}

/// The value of the table after the questions a move leaves to the same side, answered as well as can be.
fn outcome(duel: &Duel, side: usize, ahead: u32) -> f32 {
    let Some(ask) = duel.ask.as_ref().filter(|ask| ask.side == side && ahead > 0) else { return value(duel, side) };
    let given = ask.gives();
    // It keeps what it need not give.
    if ask.endless() {
        return value(duel, side);
    }
    let acts = duel.acts(side);
    // Of cards to give away one is as good as another here.
    let acts = acts.iter().take(if given { 1 } else { acts.len() });
    let after = acts.filter_map(|act| {
        let mut copy = duel.clone();
        copy.act(side, *act).ok()?;
        Some(outcome(&copy, side, ahead - 1))
    });
    after.max_by(f32::total_cmp).unwrap_or_else(|| value(duel, side))
}

/// How well a card in the hand can be done without.
fn spare(duel: &Duel, side: usize, id: Id) -> f32 {
    let mine = &duel.sides[side];
    let card = &duel.known(id).card;
    let coins = mine.inventory.len() as i32 + 1;
    let late = (card.cost - coins).max(0) as f32;
    let twins = mine.hand.iter().filter(|other| duel.known(**other).card.id == card.id).count() as f32;
    let others = mine.hand.iter().filter(|other| duel.known(**other).card.kind == Kind::Creature).count() as f32;
    match card.kind {
        // Open in the inventory it goes on helping.
        Kind::Resource => 8.0,
        Kind::Trick => 2.0 + twins * 0.5 + late,
        Kind::Creature => late * 1.5 + twins * 0.5 + if others > 3.0 { 1.0 } else { -2.0 },
    }
}

fn worth(duel: &Duel, id: Id) -> f32 {
    let (attack, defense) = duel.power(id);
    let words = duel.known(id).abilities.len() as f32;
    2.0 + 0.9 * attack as f32 + 0.9 * defense as f32 + 0.5 * words
}

/// The gems a card of a side's deck has on average.
fn gems(duel: &Duel, side: usize) -> f32 {
    let mine = duel.things.iter().filter(|thing| thing.owner == side);
    let (sum, count) = mine.fold((0, 0), |(sum, count), thing| (sum + thing.known.card.gems.iter().sum::<i32>(), count + 1));
    sum as f32 / count.max(1) as f32
}

/// How likely an attack wins, from what can be seen.
fn chance(duel: &Duel, attacker: Id, defender: Id) -> f32 {
    let flips = |id: Id| duel.flips(id) as f32 * gems(duel, duel.things[id].owner);
    let margin = duel.power(attacker).0 as f32 + flips(attacker) - duel.resists(attacker, defender) as f32 - flips(defender);
    (0.45 + margin * 0.2).clamp(0.02, 0.98)
}

/// How good the table looks for a side.
fn value(duel: &Duel, side: usize) -> f32 {
    if let Some(winner) = duel.winner {
        return if winner == side { 1e6 } else { -1e6 };
    }
    let of = |side: usize| {
        let mine = &duel.sides[side];
        let mut sum = mine.score() as f32 * SCORED + mine.hand.len() as f32 * IN_HAND + mine.inventory.len() as f32 * COIN;
        sum += mine.inventory.iter().filter(|id| duel.things[**id].open).count() as f32;
        for column in 0..COLUMNS {
            let Some(id) = mine.field[column] else { continue };
            sum += worth(duel, id);
            let thing = &duel.things[id];
            sum += if thing.stunned { -READY } else if thing.zapped { 0.0 } else { READY };
            sum += match duel.foe(id) {
                None => FREE_WAY,
                // It attacks nobody. Past it hunts one that is ready now, or one whose turn comes before the foe's.
                _ if thing.stunned => 0.0,
                Some(_) if duel.hunts_past(id) => if thing.zapped && duel.active == side { 0.0 } else { FREE_WAY },
                Some(foe) => (chance(duel, id, foe) - 0.5) * 2.0,
            };
        }
        sum
    };
    let mut sum = of(side) - of(1 - side);
    if let Some(battle) = duel.battle.as_ref().filter(|battle| !battle.shown) {
        let (attacker, defender) = (battle.attacker, battle.defender);
        if duel.column(attacker).is_some() && duel.column(defender).is_some() {
            let win = chance(duel, attacker, defender);
            let good = win * (SCORED + worth(duel, defender)) - (1.0 - win) * worth(duel, attacker);
            sum += if duel.things[attacker].owner == side { good } else { -good };
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::{super::{rules::Refused, words::{Known, tests::card}}, *};
    use std::sync::Arc;

    /// No card is lost or doubled, whatever happened: each lies in one place on its owner's side.
    fn count_all(duel: &Duel) {
        let mut found = vec![0; duel.things.len()];
        for (side, one) in duel.sides.iter().enumerate() {
            let field = one.field.iter().flatten();
            let under = field.clone().flat_map(|id| &duel.things[*id].under);
            let flipped = duel.battle.iter().flat_map(|battle| &battle.flipped[side]);
            let lying = one.deck.iter().chain(&one.hand).chain(&one.inventory).chain(&one.discard).chain(one.piles.iter().flatten());
            for id in lying.chain(field).chain(under).chain(flipped) {
                assert_eq!(duel.things[*id].owner, side, "{:?}", duel.log);
                found[*id] += 1;
            }
        }
        assert!(found.iter().all(|times| *times == 1), "{found:?}: {:?}", duel.log);
    }

    fn play(decks: [Vec<Arc<Known>>; 2], seed: u64) -> Result<Duel, Refused> {
        let mut duel = Duel::new(decks, seed as usize & 1, seed);
        let (mut moves, mut turn) = (0, duel.active);
        for _ in 0..20_000 {
            let Some(side) = duel.next() else { return Ok(duel) };
            if turn != duel.active {
                (moves, turn) = (0, duel.active);
            }
            moves += 1;
            let act = choose(&duel, side, moves).ok_or("no move")?;
            duel.act(side, act)?;
            count_all(&duel);
        }
        Err("it goes on for ever")
    }

    #[test]
    fn two_of_them_play_to_the_end() {
        let deck = || {
            (0..40)
                .map(|i| {
                    let cost = 1 + i % 5;
                    let kind = [Kind::Creature, Kind::Creature, Kind::Creature, Kind::Trick, Kind::Resource][i as usize % 5];
                    Arc::new(card(i, kind, [cost, cost + 1, cost], [i % 2, 1, 0, 0], ""))
                })
                .collect::<Vec<_>>()
        };
        for seed in 1..20 {
            let duel = play([deck(), deck()], seed).unwrap();
            assert!(duel.winner.is_some());
        }
    }

    /// With texts that move cards about, and moves at random, which try more than the computer's.
    #[test]
    fn cards_that_are_moved_about_stay_one_each() {
        const TEXTS: [(Kind, &str); 10] = [
            (Kind::Creature, "[Y]: Take a cost 1 [Chaos] creature from your discard pile and play it into an empty space for free."),
            (Kind::Creature, "Stacker\nWhen one of my allies is destroyed, you may put it face down beneath me."),
            (Kind::Creature, "Stacker\n[Y]: Put a creature or resource card from your hand face down beneath me."),
            (Kind::Creature, "When you play me, you may move one of your scored cards to one of your other score piles."),
            (Kind::Creature, "[Y]: You may score any or all of my allies."),
            (Kind::Creature, "[Spend 0] >> Draw three cards, then put any number of cards from your hand on top of your deck."),
            (Kind::Creature, "Stacker\nWhen I'm about to be destroyed, you may destroy a card beneath me instead."),
            (Kind::Resource, "When one of your creatures is about to be destroyed, you may turn me face down. If you do, put that creature in your hand instead."),
            (Kind::Resource, "[Spend 0], Turn me face down >> Flip three cards. Put all the creatures you flipped in your hand."),
            (Kind::Trick, "Look at your opponent's hand. Put any card from there on top of your opponent's deck."),
        ];
        let deck = || {
            let one = |i: usize| {
                let (kind, text) = TEXTS[i % TEXTS.len()];
                let known = card(i as i32, kind, [1, 2, 2], [1, 0, 0, 0], text);
                assert!(known.unread.is_empty(), "{text}");
                Arc::new(known)
            };
            (0..40).map(one).collect::<Vec<_>>()
        };
        let (mut at, mut asked) = (1usize, String::new());
        for seed in 0..20 {
            let mut duel = Duel::new([deck(), deck()], 0, seed);
            while let Some(side) = duel.next() {
                let acts = duel.acts(side);
                at = at.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
                let act = acts[(at >> 8) % acts.len()];
                if let (Some(ask), Act::Choose(Some(_))) = (&duel.ask, act) {
                    asked += &ask.what;
                }
                duel.act(side, act).unwrap();
                count_all(&duel);
            }
        }
        // It all came up, and was agreed to.
        let all = [
            "play it?", "Put Card", "goes beneath it", "From which pile", "Who is scored", "top of your deck",
            "card beneath it", "face down for", "opponent's hand",
        ];
        for what in all {
            assert!(asked.contains(what), "{what}");
        }
    }

    /// Everybody the game has decks for, against the next one.
    #[test]
    fn the_games_own_decks_play_to_the_end() {
        let Some(game) = std::env::var_os("FREEREALMS_GAME") else { return };
        let data = std::path::Path::new(&game).join("client/tcg/data");
        let read = |name: &str| std::fs::read(data.join(name)).unwrap();
        let cards = fr_assets::tcg::cards(&read("archetypes/storage.dat")).unwrap();
        let known: std::collections::HashMap<_, _> =
            cards.into_iter().map(|card| (card.id, Arc::new(Known::new(card)))).collect();
        let duels = fr_assets::tcg::opponents(&read("tutorial/index"), &read("tutorial/objects")).unwrap();
        let decks: Vec<Vec<_>> =
            duels.values().map(|one| one.deck.iter().filter_map(|id| known.get(id).cloned()).collect()).collect();
        let (mut turns, mut first) = (0, 0);
        for (at, deck) in decks.iter().enumerate() {
            let duel = play([deck.clone(), decks[(at + 1) % decks.len()].clone()], at as u64 + 1).unwrap();
            (turns, first) = (turns + duel.turn(), first + usize::from(duel.winner == Some(0)));
        }
        println!("{} duels, {} turns each, the first deck won {first}", decks.len(), turns as usize / decks.len());
    }
}
