//! Holds the engine against games the original engine played with itself.
//!
//! `FREEREALMS_CARD_SCRIPTS` names a client's `tcg/data/archetypes`, `FREEREALMS_CARD_GAMES` files
//! with such games; neither belongs in this repository, so without them there is nothing to do. A
//! game begins with `game` and the two decks' cards, then has one message a line as whole numbers:
//! class, the player it is about, and its fields. 56, 63 are the original's answers, 59, 60 and 62
//! what its players chose.
use super::{
    play::{Duel, Duels},
    reveal::HAND_QUESTIONS,
    run::{FACE_DOWN_CARD, SCORING, TO_INVENTORY, key},
    script::{Scripts, Value},
    table::Dice,
    world::{World, kind, prop, setting},
};
use crate::card_match::{Game, wire};
use std::{collections::{BTreeSet, VecDeque}, path::Path, sync::Arc};

const FLIPPING: i32 = 90_027;

fn ints(line: &str) -> Vec<i32> {
    line.split_whitespace().filter_map(|word| word.parse().ok()).collect()
}

fn body(class: i32, version: i32, player: i32, fields: &[i32]) -> Vec<u8> {
    let mut body = wire::play_command(class, version, player, 1);
    for value in fields {
        crate::card_service::put_int(&mut body, *value);
    }
    body
}

/// Plays one game; says where it first went another way.
fn replay(scripts: &Arc<Scripts>, decks: [Vec<i32>; 2], lines: &[Vec<i32>]) -> Result<(), String> {
    let mut duel = Duel::new(Arc::clone(scripts), decks, 1, [1; 32]);
    let table = &mut duel.start.world.table;
    let mut answers: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
    for (at, line) in lines.iter().enumerate() {
        let [class, player, fields @ ..] = &line[..] else { continue };
        match *class {
            56 => table.watched[*player as usize - 1].push_back((fields[0], fields[1])),
            63 => answers.push_back((at, body(63, 3, *player, fields))),
            wire::REVEAL_CARDS => answers.push_back((at, body(wire::REVEAL_CARDS, 2, *player, fields))),
            // Its element counters are not sent.
            73 => {
                let counted = 3 + 2 * fields[2] as usize;
                let fields = [&fields[..2], &[0], &fields[counted..]].concat();
                answers.push_back((at, body(73, 4, *player, &fields)));
            }
            _ => {}
        }
    }
    // What the first player may know of the second's cards: those played or turned up in the open.
    let open = lines.iter().flat_map(|line| match line[..] {
        [63, 2, .., SCORING | FLIPPING, _, _] => line[8..8 + line[7] as usize].to_vec(),
        [60, _, card, ..] => vec![card],
        [wire::REVEAL_CARDS, _, _, ..] => line[3..].to_vec(),
        [59, 2, card, archetype, .., action, _, _] => {
            let hides = scripts.actions.get(&action).is_some_and(|script| setting(script, key::GROUP) == TO_INVENTORY);
            let event = World::printed(scripts, archetype, prop::KIND) == Some(&Value::Int(kind::EVENT));
            if hides && !event { vec![] } else { vec![card] }
        }
        _ => vec![],
    });
    let open: BTreeSet<i32> = open.collect();
    // The first games were written down without these.
    let reveals = lines.iter().any(|line| line.first() == Some(&wire::REVEAL_CARDS));
    let mut passed_on = [Vec::new(), Vec::new()];
    let mut heard = |duel: &mut Duel, seat, bytes: &[u8]| -> Result<bool, String> {
        let Some(step) = duel.act(seat, bytes) else { return Ok(false) };
        for (window, bodies) in step.to.iter().enumerate() {
            for said in bodies {
                if let Ok(class @ (59 | 60 | 62)) = crate::card_service::class_id(said) {
                    passed_on[1 - window].push((class, wire::played(class, said).unwrap()));
                }
            }
        }
        for said in &step.to[0] {
            if let Ok([card, name, _]) = wire::played(56, said).as_deref()
                && let (card, name) = (*card, *name)
                && card > 2_000_000
                && name != wire::UNKNOWN_CARD
                && !HAND_QUESTIONS.iter().any(|one| one.stand_in == name)
                && !open.contains(&card)
            {
                return Err(format!("told that the hidden {card} is {name}"));
            }
            let class = crate::card_service::class_id(said).unwrap();
            if !matches!(class, 63 | 73 | wire::REVEAL_CARDS) || class == wire::REVEAL_CARDS && !reveals {
                continue;
            }
            match answers.pop_front() {
                Some((_, wanted)) if wanted == *said => {}
                Some((at, wanted)) => {
                    let fields = wire::played(class, said).unwrap();
                    let whose = if wanted.get(9) == said.get(9) { "same" } else { "other" };
                    return Err(format!("line {at} {:?}\n   here {fields:?}, {whose} player", lines[at]));
                }
                None => return Err("more answers than the original".into()),
            }
        }
        Ok(true)
    };
    let mut ready = Vec::new();
    crate::card_service::put_headers(&mut ready, wire::READY_FOR_START, 2);
    heard(&mut duel, 0, &ready)?;
    heard(&mut duel, 1, &ready)?;
    let mut last: Option<&Vec<i32>> = None;
    let mut made = [Vec::new(), Vec::new()];
    for (at, line) in lines.iter().enumerate() {
        let [class @ (59 | 60 | 62), player, fields @ ..] = &line[..] else { continue };
        let taken = heard(&mut duel, *player as usize - 1, &body(*class, 3, *player, fields))
            .map_err(|error| format!("after line {at} {line:?}: {error}"))?;
        // The original's computer player tries a pick out on a copy first and says it twice.
        if !taken && !(*class == 60 && last == Some(line)) {
            return Err(format!("line {at} {line:?} refused, turn {}", duel.start.world.turn + 1));
        }
        if taken {
            made[*player as usize - 1].push((*class, fields.to_vec()));
        }
        last = Some(line);
    }
    for (made, passed_on) in made.iter().zip(&passed_on) {
        // A face-down card is passed on by its number alone.
        let open = |choice: &(i32, Vec<i32>)| choice.1.get(1) != Some(&FACE_DOWN_CARD.0);
        let mut pairs = made.iter().zip(passed_on);
        if let Some((made, passed_on)) =
            pairs.find(|(made, passed_on)| made != passed_on && (open(passed_on) || made.1[0] != passed_on.1[0]))
        {
            return Err(format!("{made:?} was passed on as {passed_on:?}"));
        }
        if made.len() != passed_on.len() {
            return Err(format!("{} choices, {} passed on", made.len(), passed_on.len()));
        }
    }
    match (answers.front(), duel.over()) {
        (Some((at, _)), _) => Err(format!("line {at} {:?} never came", lines[*at])),
        (None, false) => Err("the game is not over".into()),
        (None, true) => Ok(()),
    }
}

#[test]
fn card_games_of_the_original_go_the_same_way() {
    let path = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    let (Some(scripts), Some(games)) = (path("FREEREALMS_CARD_SCRIPTS"), path("FREEREALMS_CARD_GAMES"))
    else {
        return;
    };
    let scripts = Scripts::load(&scripts).unwrap();
    let rules = Duels::new(scripts.clone());
    let scripts = Arc::new(scripts);
    let text = |path: &Path| std::fs::read_to_string(path).unwrap();
    let (mut same, mut other, mut skipped) = (0, Vec::new(), 0);
    for (number, game) in text(&games).split("game\n").skip(1).enumerate() {
        let mut lines: Vec<Vec<i32>> = game.lines().map(ints).collect();
        let decks = [lines.remove(0), lines.remove(0)];
        let cards: BTreeSet<i32> = rules.unplayable_cards(&decks.concat());
        if lines.iter().any(|line| line.first() == Some(&59) && cards.contains(&line[3])) {
            skipped += 1;
            continue;
        }
        match replay(&scripts, decks, &lines) {
            Ok(()) => same += 1,
            Err(error) => other.push(format!("game {number}: {error}")),
        }
    }
    assert!(other.is_empty(), "{skipped} skipped, {same} the same, {}:\n{}", other.len(), other.join("\n"));
    assert!(same > 0);
}

/// Choices that could be somebody's to make now, many of them wrong.
fn guesses(duel: &Duel, asked: usize, dice: &mut Dice) -> Vec<(i32, Vec<i32>)> {
    let here = duel.here();
    let world = &here.world;
    let turn = world.turn as i32;
    let name = |card| world.table.archetype(card).unwrap_or(0);
    let mut all = world.in_play();
    all.extend(world.hand(asked));
    let mut plays = Vec::new();
    for card in all.iter().filter(|card| world.owner(**card) == asked + 1) {
        for list in [prop::PLAYS, prop::ABILITIES] {
            for action in world.actions(*card, list) {
                let play = |on: i32| {
                    let aimed = i32::from(on != 0);
                    vec![*card, name(*card), 0, on, name(on), 0, aimed, 0, 0, 0, 0, action, aimed, 0]
                };
                match here.ready_to(*card, action, false, 0) {
                    Some(env) if env.asked => plays.extend(all.iter().map(|on| (59, play(*on)))),
                    Some(_) => plays.push((59, play(0))),
                    None => {}
                }
            }
        }
    }
    let known = 1_000_001..1_000_060;
    let known = known.clone().chain(known.map(|card| card + 1_000_000));
    plays.extend(known.map(|card| (60, vec![card, name(card), 0, world.owner(card) as i32, 0])));
    dice.shuffle(&mut plays);
    let mut buttons = Vec::new();
    for state in [258, 247, 250, 90_023] {
        buttons.extend([1, 2].map(|button| (62, vec![button, turn, state])));
    }
    dice.shuffle(&mut buttons);
    let mut first = vec![true, true, true, false];
    dice.shuffle(&mut first);
    if first[0] { [plays, buttons].concat() } else { [buttons, plays].concat() }
}

/// The name of a card of the other player's that a window has just learnt without right: `open` holds
/// every card that both have seen so far.
fn told_too_much(duel: &Duel, to: &[Vec<Vec<u8>>; 2], open: &mut BTreeSet<i32>) -> Option<[i32; 2]> {
    let world = &duel.here().world;
    for said in to.iter().flatten() {
        let Ok(class) = crate::card_service::class_id(said) else { continue };
        match (class, wire::played(class, said).as_deref()) {
            (63, Ok([.., SCORING | FLIPPING, _, _])) => {
                let Ok(fields) = wire::played(63, said) else { continue };
                open.extend(&fields[6..6 + fields[5] as usize]);
            }
            (wire::REVEAL_CARDS, Ok(fields)) => open.extend(&fields[1..]),
            (59 | 60, Ok([card, name, ..])) if *name != FACE_DOWN_CARD.0 => _ = open.insert(*card),
            _ => {}
        }
    }
    let up = world.in_play().into_iter().filter(|card| world.number(*card, prop::FACE_DOWN) == 0);
    open.extend(up);
    let told = to.iter().enumerate().flat_map(|(window, all)| all.iter().map(move |said| (window, said)));
    told.filter_map(|(window, said)| Some((window, wire::played(56, said).ok()?))).find_map(|(window, one)| {
        let [card, name] = [one[0], one[1]];
        let hidden = world.owner(card) == 2 - window && !open.contains(&card);
        (hidden && world.table.archetype(card) == Some(name)).then_some([card, name])
    })
}

/// Matches of chance: whatever is chosen, the game goes on to an end, and no window is told a
/// card it may not know. `FREEREALMS_CARD_DECKS` names files with a deck each.
#[test]
fn card_games_of_chance_come_to_an_end() {
    let path = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    let Some(scripts) = path("FREEREALMS_CARD_SCRIPTS") else { return };
    let scripts = Arc::new(Scripts::load(&scripts).unwrap());
    let decks: Vec<Vec<i32>> = std::env::var("FREEREALMS_CARD_DECKS")
        .map(|files| files.split(':').map(|file| ints(&std::fs::read_to_string(file).unwrap())).collect())
        .unwrap_or_default();
    if decks.is_empty() {
        return;
    }
    let count = std::env::var("FREEREALMS_CARD_MATCHES").ok().and_then(|count| count.parse().ok()).unwrap_or(8_u8);
    for match_number in 0..count {
        // Every deck meets itself first, then the next one, and so on.
        let (number, all) = (usize::from(match_number), decks.len());
        let pair = [number, number + number / all].map(|at| decks[at % all].clone());
        let mut duel = Duel::new(Arc::clone(&scripts), pair, 1000, [match_number; 32]);
        let mut dice = Dice::new([match_number + 1; 32]);
        let mut ready = Vec::new();
        crate::card_service::put_headers(&mut ready, wire::READY_FOR_START, 2);
        duel.act(0, &ready);
        let mut step = duel.act(1, &ready).unwrap();
        let mut made = 0;
        let mut open = BTreeSet::new();
        while step.result.is_none() {
            let told = told_too_much(&duel, &step.to, &mut open);
            assert_eq!(told, None, "match {match_number} after {made} choices");
            let seat = step.waiting.iter().position(|waits| *waits).unwrap();
            let tried = guesses(&duel, seat, &mut dice);
            let mut act = |choice: &(i32, Vec<i32>)| duel.act(seat, &body(choice.0, 3, seat as i32 + 1, &choice.1));
            let next = tried.iter().find_map(&mut act);
            step = next.unwrap_or_else(|| panic!("match {match_number}: nothing to do after {made} choices"));
            made += 1;
        }
        eprintln!("match {match_number}: {made} choices, {} turns, {:?}", duel.start.world.turn + 1, step.result);
        if let Some(to) = path("FREEREALMS_CARD_HISTORY") {
            for seat in 0..2 {
                let all = duel.resume(seat).unwrap();
                let hex = |body: &Vec<u8>| body.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
                let lines: Vec<String> = all.iter().map(hex).collect();
                std::fs::write(to.join(format!("m{match_number}-{seat}.txt")), lines.join("\n")).unwrap();
            }
        }
    }
}
