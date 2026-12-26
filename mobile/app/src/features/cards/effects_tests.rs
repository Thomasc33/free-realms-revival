//! One table of real card texts for each group of effects. Three creatures of 2 attack and 2 defense
//! stand on each side; the card is played and every question is answered with its first choice.
use super::*;
use super::super::{
    rules::{Act, COLUMNS, Spots, Stage, Thing},
    words::tests::card,
};
use std::sync::Arc;

const NATURE: i32 = 1;
const HEROIC: i32 = 2;
/// Two gems on each card.
const GEMS: i32 = 4;

#[derive(Clone, Copy, PartialEq)]
enum Move {
    /// My middle creature attacks, or defends itself, and wins by so much.
    Attack(i32),
    Defend(i32),
    /// The middle one of this side, with nobody in its way.
    Hunt(usize),
    /// The card's action in my turn.
    Use,
    /// The card is a creature and takes the middle place.
    Play,
    /// The other side plays another into the middle, or I do.
    Arrive(usize),
}
use Move::*;

struct Table {
    duel: Duel,
    mine: [Id; COLUMNS],
    foes: [Id; COLUMNS],
    card: Id,
    answers: bool,
    /// Attack of mine and defense of the foe in the battle, before anybody passes.
    power: [(i32, i32); 2],
}

impl Table {
    /// `cast`: what is special about my creatures.
    fn new(kind: Kind, text: &str, cast: i32, scored: [usize; 2]) -> Self {
        let plain = |id: i32| {
            let mut known = card(id, Kind::Creature, [2, 2, 2], [0; 4], "");
            if cast & NATURE != 0 {
                known.card.sphere = Some(fr_assets::tcg::Sphere::Nature);
            }
            known.card.hero = cast & HEROIC != 0;
            if cast & GEMS != 0 {
                known.card.gems = [0, 1, 1, 0];
            }
            Arc::new(known)
        };
        let deck = || (0..40).map(plain).collect::<Vec<_>>();
        let mut duel = Duel::new([deck(), deck()], 0, 7);
        duel.act(0, Act::Keep).unwrap();
        duel.act(1, Act::Keep).unwrap();
        // As in a later turn.
        duel.draw(0, 2);
        let mut stand = |side: usize| {
            [0, 1, 2].map(|column| {
                let id = duel.sides[side].hand.remove(0);
                duel.sides[side].field[column] = Some(id);
                id
            })
        };
        let (mine, foes) = (stand(0), stand(1));
        let known = card(99, kind, [0, 2, 2], [0; 4], text);
        assert_eq!(known.unread, Vec::<String>::new(), "{text}");
        let id = duel.sides[0].hand[0];
        duel.things[id].known = Arc::new(known);
        for (side, count) in scored.into_iter().enumerate() {
            let cards = {
                let deck = &mut duel.sides[side].deck;
                deck.split_off(deck.len() - count)
            };
            duel.sides[side].piles[1] = cards;
        }
        // Enough of everything, and a card in the inventories to be turned over.
        for side in [0, 1] {
            let other = duel.sides[side].hand.pop().unwrap();
            duel.sides[side].inventory.push(other);
            duel.things[other].open = true;
            duel.sides[side].coins = 5;
        }
        let mut table = Self { duel, mine, foes, card: id, answers: true, power: [(0, 0); 2] };
        if kind == Kind::Resource {
            table.duel.sides[0].hand.retain(|one| *one != id);
            table.duel.sides[0].inventory.push(id);
            table.duel.things[id].open = true;
            table.duel.things[id].zapped = text.contains("f I'm zapped");
        }
        table
    }

    /// My middle creature is the card itself.
    fn standing(self) -> Self {
        self.at(1)
    }

    /// The card stands in this column.
    fn at(mut self, column: usize) -> Self {
        self.duel.sides[0].hand.retain(|one| *one != self.card);
        let old = self.duel.sides[0].field[column].replace(self.card).unwrap();
        self.duel.sides[0].deck.insert(0, old);
        self.mine[column] = self.card;
        self
    }

    fn act(&mut self, side: usize, act: Act) {
        self.duel.act(side, act).unwrap_or_else(|why| panic!("{act:?}: {why}"));
        self.answer();
    }

    fn answer(&mut self) {
        while let Some(ask) = &self.duel.ask {
            let choice = if self.answers || !ask.optional { ask.from.first().copied() } else { None };
            self.duel.act(ask.side, Act::Choose(choice)).unwrap();
        }
    }

    fn play(mut self, what: Move) -> Self {
        match what {
            Attack(by) | Defend(by) => {
                let attacking = matches!(what, Attack(_));
                // The attack of one against the defense of the other: mine is as much more as wanted.
                let bonus = if attacking { (by, 0) } else { (0, by) };
                self.duel.things[self.mine[1]].turn = bonus;
                self.duel.active = usize::from(!attacking);
                self.duel.stage = Stage::Go;
                self.act(self.duel.active, Act::Attack(1));
                if let Some(battle) = &mut self.duel.battle {
                    battle.next = 0;
                }
                match self.duel.known(self.card).card.kind {
                    Kind::Trick => self.act(0, Act::Trick(self.card)),
                    _ => {
                        if self.duel.acts(0).contains(&Act::Use(self.card, 0)) {
                            self.act(0, Act::Use(self.card, 0));
                        }
                    }
                }
                self.power = [self.mine[1], self.foes[1]].map(|id| self.duel.power(id));
                while let Some(side) = self.duel.next().filter(|_| self.duel.battle.is_some()) {
                    let act = if self.duel.battle.as_ref().is_some_and(|battle| battle.shown) { Act::Settle } else { Act::Pass };
                    self.act(side, act);
                }
            }
            Hunt(side) => {
                let gone = self.duel.sides[1 - side].field[1].take().unwrap();
                self.duel.sides[1 - side].deck.insert(0, gone);
                (self.duel.active, self.duel.stage) = (side, Stage::Go);
                self.act(side, Act::Hunt(1));
            }
            Use => self.act(0, Act::Use(self.card, 0)),
            Play => {
                self.act(0, Act::Play(self.card, 1));
                self.mine[1] = self.card;
            }
            Arrive(side) => {
                self.duel.active = side;
                let id = self.duel.sides[side].hand.iter().copied().find(|id| *id != self.card).unwrap();
                self.act(side, Act::Play(id, 1));
            }
        }
        self
    }

    /// The creatures by their columns: ready, zapped, stunned, none or somebody new (N: no longer ready). Then the scored
    /// cards, my hand, my coins, and whether the card still lies open or stands.
    fn shows(&self) -> String {
        let row = |side: usize, was: [Id; COLUMNS]| -> String {
            (0..COLUMNS)
                .map(|at| match self.duel.sides[side].field[at] {
                    None => '-',
                    Some(id) if !was.contains(&id) => if self.duel.is(id, State::Ready) { 'n' } else { 'N' },
                    Some(id) if self.duel.things[id].stunned => 's',
                    Some(id) if self.duel.things[id].zapped => 'z',
                    Some(_) => 'r',
                })
                .collect()
        };
        let [me, they] = &self.duel.sides;
        let card = if me.hand.contains(&self.card) {
            "hand"
        } else if me.discard.contains(&self.card) {
            "gone"
        } else if self.duel.things[self.card].open || self.duel.column(self.card).is_some() {
            if self.duel.things[self.card].zapped { "zapped" } else { "open" }
        } else {
            "closed"
        };
        format!("{} {} {}:{} {} {} {card}", row(0, self.mine), row(1, self.foes), me.score(), they.score(), me.hand.len(), me.coins)
    }
}

fn check(rows: &[(Kind, i32, [usize; 2], &str, Move, &str)]) {
    let mut wrong = Vec::new();
    for (kind, cast, scored, text, what, wanted) in rows {
        let table = Table::new(*kind, text, *cast, *scored);
        let table = if *kind == Kind::Creature && !matches!(what, Play) { table.standing() } else { table };
        let shown = table.play(*what).shows();
        if shown != *wanted {
            wrong.push(format!("{shown} instead of {wanted}: {text}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

const C: Kind = Kind::Creature;
const R: Kind = Kind::Resource;
const T: Kind = Kind::Trick;

#[test]
fn crush_needs_a_win_by_so_much() {
    let mirror = "When your attacking creature wins a battle by 4 or more, you may turn me over. If you do, ready that creature.";
    let mirror = &format!("<i>Crush - </i> {mirror}");
    let boot = "<i>Crush - </i> If it wins the battle by 4 or more, ready it.";
    let demon = "<i>Crush - </i> When I win a battle by 4 or more, score an extra card.";
    check(&[
        (R, 0, [0; 2], mirror, Attack(4), "rrr r-r 1:0 3 5 closed"),
        (R, 0, [0; 2], mirror, Attack(3), "rzr r-r 1:0 3 5 open"),
        (R, 0, [0; 2], mirror, Defend(4), "rrr r-r 0:0 3 5 open"),
        (C, 0, [0; 2], demon, Attack(4), "rzr r-r 2:0 3 5 zapped"),
        (C, 0, [0; 2], demon, Attack(3), "rzr r-r 1:0 3 5 zapped"),
        (T, 0, [0; 2], boot, Attack(4), "rrr r-r 1:0 3 5 gone"),
        (T, 0, [0; 2], boot, Attack(3), "rzr r-r 1:0 3 5 gone"),
        (T, 0, [0; 2], "<i>Crush - </i> If your attacking [Chaos] creature wins the battle by 4 or more, stun all your opponent's creatures.", Attack(4), "rzr s-s 1:0 3 5 gone"),
        (T, NATURE, [0; 2], "<i>Crush - </i> If your attacking [Chaos] creature wins the battle by 4 or more, stun all your opponent's creatures.", Attack(4), "rzr r-r 1:0 3 5 gone"),
        (T, 0, [0; 2], "<i>Crush</i> - If it wins the battle by 4 or more, ready and move it.", Attack(5), "rrr r-r 1:0 3 5 gone"),
        (T, 0, [0; 2], "<i>Crush - </i> If it wins the battle by 4 or more, put me in your hand.", Attack(4), "rzr r-r 1:0 4 5 hand"),
        (T, 0, [2, 2], "<i>Crush - </i> If it wins the battle by 4 or more, destroy an opponent's scored card.", Attack(4), "rzr r-r 3:1 3 5 gone"),
        (R, 0, [0; 2], "<i>Crush - </i>If your [Chaos] creature wins a battle by 4 or more, you may discard a card. If you do, draw a card.", Attack(4), "rzr r-r 1:0 3 5 open"),
        (R, 0, [0; 2], "[Stars 0], Zap me >> Your attacking [Chaos] creature gets +2 attack.\n<i>Crush</i> - If it wins by 4 or more, ready me.", Attack(2), "rzr r-r 1:0 3 5 open"),
        (R, 0, [0; 2], "[Stars 0], Zap me >> Your attacking [Chaos] creature gets +2 attack.\n<i>Crush</i> - If it wins by 4 or more, ready me.", Attack(1), "rzr r-r 1:0 3 5 zapped"),
    ]);
}

#[test]
fn plunder_counts_what_the_foe_has_scored() {
    let joke = "<link target=\"msg:27826\">Plunder 3</link>: When I win a battle, score an extra card.";
    check(&[
        (C, 0, [0, 3], joke, Attack(1), "rzr r-r 2:3 3 5 zapped"),
        (C, 0, [3, 2], joke, Attack(1), "rzr r-r 4:2 3 5 zapped"),
        (C, 0, [0, 4], "<link>Plunder 4</link>: [Spend 0], Zap me >> Destroy an opponent's scored card.", Use, "rzr rrr 0:3 3 5 zapped"),
    ]);
    let drake = "<link>Plunder 2</link>: I get <b>+2 defense</b>.";
    for (scored, defense) in [([0, 2], 4), ([2, 1], 2)] {
        let table = Table::new(C, drake, 0, scored).standing();
        assert_eq!(table.duel.power(table.card).1, defense);
    }
}

#[test]
fn a_zapped_card_waits_for_others() {
    let monkey = "When your [Nature] creature wins a battle, if I'm zapped, score an extra card.";
    check(&[
        (R, NATURE, [0; 2], monkey, Attack(1), "rzr r-r 2:0 3 5 zapped"),
        (R, 0, [0; 2], monkey, Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (R, 0, [0; 2], "When one of your creatures is destroyed, if I'm zapped, draw a card.", Attack(-1), "r-r rrr 0:0 4 5 zapped"),
        (R, 0, [0; 2], "When one of your creatures hunts, if I'm zapped, draw a card.", Hunt(0), "rzr r-r 1:0 4 5 zapped"),
        (R, 0, [0; 2], "When an opponent's creature hunts, if I'm zapped, stun that creature and turn me face down.", Hunt(1), "r-r rsr 0:1 3 5 closed"),
        (R, 0, [0; 2], "When an opponent's creature hunts, if I'm zapped, destroy that creature and turn me face down.", Hunt(1), "r-r r-r 0:1 3 5 closed"),
        (R, 0, [0, 2], "When your creature wins a battle, if I'm zapped, destroy an opponent's scored card in that creature's column and turn me face down.", Defend(1), "rrr r-r 0:1 3 5 closed"),
        (R, 0, [0; 2], "When your attacking creature wins a battle, if I'm zapped, ready that creature.", Attack(1), "rrr r-r 1:0 3 5 zapped"),
    ]);
    // Not while it is ready.
    let mut table = Table::new(R, "When one of your creatures hunts, if I'm zapped, draw a card.", 0, [0; 2]);
    table.duel.things[table.card].zapped = false;
    assert_eq!(table.play(Hunt(0)).shows(), "rzr r-r 1:0 3 5 open");
    // The coin buys defense for that creature as long as the card stays zapped.
    let shield = "When you play a creature, if I'm zapped, you may pay an extra coin. If you do, that creature gets +2 defense while I'm zapped. When you ready me, turn me face down.";
    let mut table = Table::new(R, shield, 0, [0; 2]).play(Arrive(0));
    let new = table.duel.sides[0].field[1].unwrap();
    assert_eq!((table.duel.power(new).1, table.duel.sides[0].coins), (4, 2));
    table.act(0, Act::End);
    table.act(1, Act::End);
    assert_eq!((table.duel.power(new).1, table.duel.things[table.card].open), (2, false));
}

#[test]
fn you_may_is_a_question_and_no_is_an_answer() {
    let rows: &[(Kind, &str, Move, &str, &str)] = &[
        (R, "When your creature wins a battle, you may turn me face down. If you do, draw a card (or two cards, if your Hero is battling).", Attack(1), "rzr r-r 1:0 4 5 closed", "rzr r-r 1:0 3 5 open"),
        (R, "When your creature wins a battle, you may destroy me. If you do, destroy an opponent's creature next to your creature's foe.", Attack(1), "rzr --r 1:0 3 5 gone", "rzr r-r 1:0 3 5 open"),
        (R, "When your creature wins a battle, you may turn me face down. If you do, stun an opponent's creature next to your creature's foe.", Attack(1), "rzr s-r 1:0 3 5 closed", "rzr r-r 1:0 3 5 open"),
        (R, "When your creature wins a battle, you may destroy me. If you do, score a card for each opponent's creature next to your creatures foe.", Attack(1), "rzr r-r 3:0 3 5 gone", "rzr r-r 1:0 3 5 open"),
        (R, "When an opponent's creature hunts, you may turn me face down. If you do, draw a card.", Hunt(1), "r-r rzr 0:1 4 5 closed", "r-r rzr 0:1 3 5 open"),
        (R, "When you chase a creature, you may turn me face down. If you do, draw a number of cards equal to that creature's cost.", Arrive(0), "rnr rrr 0:0 4 3 closed", "rnr rrr 0:0 2 3 open"),
        (C, "When you play me, you may zap one of my allies. Then score a card for each of my zapped allies.", Play, "zrr rrr 1:0 3 5 open", "rrr rrr 0:0 3 5 open"),
        (C, "When you play me you may zap me and pay 2 extra coins. If you do, all my allies get +2 defense until you ready me.", Play, "rzr rrr 0:0 3 3 zapped", "rrr rrr 0:0 3 5 open"),
        (C, "When you play me, you may pay an extra coin. If you do, my foe attacks.", Play, "rrr rrr 0:0 3 4 open", "rrr rrr 0:0 3 5 open"),
        (T, "If it wins the battle, you may turn one of your resources face down. If you do, ready your battling creature and move it.", Attack(1), "rrr r-r 1:0 3 5 gone", "rzr r-r 1:0 3 5 gone"),
    ];
    let mut wrong = Vec::new();
    for (kind, text, what, yes, no) in rows {
        for (answers, wanted) in [(true, yes), (false, no)] {
            let mut table = Table::new(*kind, text, 0, [0; 2]);
            table.answers = answers;
            let shown = table.play(*what).shows();
            if shown != *wanted {
                wrong.push(format!("{shown} instead of {wanted}: {answers} {text}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    // To move is asked only with a free place beside.
    let runner = "When your opponent plays my foe, you may move me.";
    for (free, wanted) in [(false, "rrr rnr 0:0 3 5 open"), (true, "rr- rnr 0:0 3 5 open")] {
        let mut table = Table::new(C, runner, 0, [0; 2]).standing();
        if free {
            let gone = table.duel.sides[0].field[2].take().unwrap();
            table.duel.sides[0].deck.insert(0, gone);
        }
        table.duel.active = 1;
        let foe = table.duel.sides[1].hand[0];
        table.duel.act(1, Act::Play(foe, 1)).unwrap();
        assert_eq!(table.duel.ask.as_ref().map(|ask| (ask.side, ask.yes_or_no())), free.then_some((0, true)));
        table.answers = false;
        table.answer();
        assert_eq!(table.shows(), wanted);
    }
    // Nobody is asked for what cannot be paid.
    let mut table = Table::new(C, "When you play me, you may pay an extra coin. If you do, my foe attacks.", 0, [0; 2]);
    table.duel.sides[0].coins = 0;
    table.duel.act(0, Act::Play(table.card, 1)).unwrap();
    assert!(table.duel.ask.is_none());
}

#[test]
fn draws_and_scores_are_counted() {
    check(&[
        (T, 0, [0; 2], "Draw a card for each creature you have in play.", Attack(1), "rzr r-r 1:0 6 5 gone"),
        (T, 0, [0; 2], "Draw a card (or two cards, if your [Chaos] creature is battling).", Attack(1), "rzr r-r 1:0 5 5 gone"),
        (T, NATURE, [0; 2], "Draw a card (or two cards, if your [Chaos] creature is battling).", Attack(1), "rzr r-r 1:0 4 5 gone"),
        (T, 0, [0; 2], "The winner of the battle draws two cards.", Attack(1), "rzr r-r 1:0 5 5 gone"),
        (T, 0, [0; 2], "Stun an opponent's creature for each of your [Chaos] creatures.", Attack(1), "rzr s-s 1:0 3 5 gone"),
        (C, NATURE, [0; 2], "When I win a battle, draw a card for each of my [Nature] allies.", Attack(1), "rzr r-r 1:0 5 5 zapped"),
        (C, 0, [0; 2], "When I hunt, score an extra card for each of my Animal allies.", Hunt(0), "rzr r-r 3:0 3 5 zapped"),
        (C, 0, [0; 2], "When you play me, gain a coin for each of my allies (and an extra coin for each of my Animal allies).", Play, "rrr rrr 0:0 3 9 open"),
        (C, 0, [0; 2], "When I chase a creature, gain a number of coins equal to its cost.", Play, "rrr rrr 0:0 3 7 open"),
        (R, 0, [0; 2], "[Spend 1], Turn me face down >> Discard up to two cards, then draw that many cards.", Use, "rrr rrr 0:0 3 4 closed"),
        (R, 0, [0; 2], "[Spend 2], Turn me face down >> Discard up to three cards, then draw that many cards, plus one.", Use, "rrr rrr 0:0 4 3 closed"),
        (R, 0, [0; 2], "[Spend 2], Turn me face down >> Score a card for each of your Animals that has no foe.", Use, "rrr rrr 0:0 3 3 closed"),
        (C, 0, [0; 2], "When I'm attacked by a foe with 3 attack or less, draw a card.", Defend(1), "rrr r-r 0:0 4 5 open"),
        (C, 0, [0; 2], "When I'm attacked by a foe with 1 attack or less, draw a card.", Defend(1), "rrr r-r 0:0 3 5 open"),
        (C, 0, [0; 2], "[Stars 1] >> Draw a card. You can't do this unless I'm battling.", Attack(1), "rzr r-r 1:0 4 5 zapped"),
    ]);
}

#[test]
fn a_creature_without_a_foe_is_counted() {
    let text = "[Spend 2], Turn me face down >> Score a card for each of your Animals that has no foe.";
    let mut table = Table::new(R, text, 0, [0; 2]);
    for column in [0, 2] {
        let gone = table.duel.sides[1].field[column].take().unwrap();
        table.duel.sides[1].deck.insert(0, gone);
    }
    assert_eq!(table.play(Use).shows(), "rrr -r- 2:0 3 3 closed");
}

/// The power of my creature and of its foe in a battle that I would win by one.
fn powers(rows: &[(Kind, i32, [usize; 2], &str, Move, [(i32, i32); 2])]) {
    let mut wrong = Vec::new();
    for (kind, cast, scored, text, what, wanted) in rows {
        let table = Table::new(*kind, text, *cast, *scored);
        let table = if *kind == Kind::Creature { table.standing() } else { table };
        let power = table.play(*what).power;
        if power != *wanted {
            wrong.push(format!("{power:?} instead of {wanted:?}: {text}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_bonus_is_counted_or_larger_and_a_foe_weaker() {
    let toss = "Your attacking creature gets +3 attack (or +5 attack, if you have a Hero in play).";
    let spin = "Your battling creature gets +1 attack and +1 defense. If it has at least three cards in its score pile, it gets +2 attack and +2 defense instead.";
    let none = [0; 2];
    powers(&[
        (T, 0, none, toss, Attack(1), [(6, 2), (2, 2)]),
        (T, HEROIC, none, toss, Attack(1), [(8, 2), (2, 2)]),
        (T, 0, [2, 3], spin, Attack(1), [(4, 3), (2, 2)]),
        (T, 0, [3, 0], spin, Attack(1), [(5, 4), (2, 2)]),
        (R, HEROIC, none, "All your creatures get +1 defense while you have a Hero in play.", Attack(1), [(3, 3), (2, 2)]),
        (R, 0, none, "All your creatures get +1 defense while you have a Hero in play.", Attack(1), [(3, 2), (2, 2)]),
        // Three cards are in each hand.
        (C, 0, none, "I get +1 defense for each card in your hand.", Attack(1), [(3, 5), (2, 2)]),
        (T, 0, none, "Your defending creature gets +1 defense for each card in your opponent's hand.", Defend(1), [(2, 5), (2, 2)]),
        (T, 0, none, "Discard any number of cards. Your attacking creature gets +2 attack for each card you discarded.", Attack(1), [(9, 2), (2, 2)]),
        (T, 0, none, "For each ally next to it, your battling creature gets +1 attack and +1 defense.", Attack(1), [(5, 4), (2, 2)]),
        (T, 0, none, "Your defending creature gets +2 defense for each opponent's creature next to its foe.", Defend(1), [(2, 7), (2, 2)]),
        (C, 0, none, "My foe gets -1 defense.", Attack(1), [(3, 2), (2, 1)]),
        (T, 0, none, "The opponent's battling creature gets -2 defense.", Attack(1), [(3, 2), (2, 0)]),
        (R, 0, none, "[Stars 1], Zap me >> Your defending creature gets +1 defense for each trick you play. At the end of the battle, turn me face down.", Defend(1), [(2, 3), (2, 2)]),
    ]);
    // "Each trick you play after me", as they are played.
    let wall = "Your battling creature gets +2 attack and +1 defense for each trick you play after me during the battle.";
    let mut table = Table::new(T, wall, 0, none);
    let other = table.duel.sides[0].hand.iter().copied().find(|id| *id != table.card).unwrap();
    table.duel.things[other].known = Arc::new(card(98, T, [0; 3], [0; 4], ""));
    table.duel.act(0, Act::Attack(1)).unwrap();
    let mut before = Vec::new();
    for trick in [table.card, other] {
        table.duel.act(0, Act::Trick(trick)).unwrap();
        before.push(table.duel.power(table.mine[1]));
        table.duel.act(1, Act::Pass).unwrap();
    }
    assert_eq!(before, [(2, 2), (4, 3)]);
}

#[test]
fn neighbours_are_the_columns_beside() {
    check(&[
        (C, 0, [0; 2], "When I win a battle, stun an opponent's creature next to my foe.", Attack(1), "rzr s-r 1:0 3 5 zapped"),
        (C, 0, [0; 2], "When I win a battle, destroy all opponent's creatures next to my foe.", Defend(1), "rrr --- 0:0 3 5 open"),
        (C, 0, [0; 2], "When I win a battle, put all opponent's creatures next to my foe in their owner's hands.", Attack(1), "rzr --- 1:0 3 5 zapped"),
        (T, 0, [0; 2], "Your attacking creature gets +2 attack. If it wins the battle, stun an opponent's creature next to its foe.", Attack(0), "rzr s-r 1:0 3 5 gone"),
    ]);
}

#[test]
fn stars_and_coins_are_more() {
    let stars = |kind, text: &str, scored| {
        let table = Table::new(kind, text, 0, scored);
        let mut table = if kind == C { table.standing() } else { table };
        table.duel.act(0, Act::Attack(1)).unwrap();
        if kind == T {
            table.duel.act(0, Act::Trick(table.card)).unwrap();
        }
        table.duel.battle.as_ref().unwrap().stars
    };
    assert_eq!(stars(C, "", [0; 2]), [1, 1]);
    assert_eq!(stars(C, "You get an extra star while I'm battling.", [0; 2]), [2, 1]);
    assert_eq!(stars(T, "You get four extra stars.", [0; 2]), [5, 1]);
    let kart = "Collect 4: Each card in your inventory provides an extra coin and star.";
    assert_eq!((stars(C, kart, [4, 0]), stars(C, kart, [3, 0])), ([2, 1], [1, 1]));
}

#[test]
fn other_wordings_do_the_same() {
    check(&[
        (R, 0, [0; 2], "[Spend 3], Turn me face down >> Choose the foe of one of your [Chaos] creatures. Put that foe in its owner's hand.", Use, "rrr -rr 0:0 3 2 closed"),
        (R, HEROIC, [0; 2], "[Stars 1], Destroy me >> End the battle. If your Hero was battling, stun its foe.", Attack(1), "rzr rsr 0:0 3 5 gone"),
        (R, 0, [0; 2], "[Stars 1], Destroy me >> End the battle. If your Hero was battling, stun its foe.", Attack(1), "rzr rrr 0:0 3 5 gone"),
        (T, 0, [0; 2], "If your battling creature wins the battle, destroy an opponent's creature in another column.", Attack(1), "rzr --r 1:0 3 5 gone"),
        (R, 0, [0; 2], "[Spend 4], Turn me face down >> Stun up to two of your opponent's creatures.", Use, "rrr ssr 0:0 3 1 closed"),
        (T, 0, [0; 2], "Stun two of your opponent's creatures.", Attack(1), "rzr s-r 1:0 3 5 gone"),
        (T, 0, [0; 2], "Stun all of your opponent's creatures.", Attack(1), "rzr s-s 1:0 3 5 gone"),
        (R, HEROIC, [0; 2], "[Spend 1], Turn me face down >> Turn an opponent's resource face down (or turn two face down, if you have a Hero in play).", Use, "rrr rrr 0:0 3 4 closed"),
        (T, 0, [0; 2], "At the end of the battle, destroy the opponent's battling creature.", Attack(-1), "r-r r-r 0:0 3 5 gone"),
        (T, 0, [0; 2], "The winner of the battle scores an extra card.", Attack(-1), "r-r rrr 0:1 3 5 gone"),
        (T, 0, [0; 2], "Stun your battling [Chaos] creature and its foe. End the battle.", Attack(1), "rsr rsr 0:0 3 5 gone"),
        (T, NATURE, [0; 2], "Stun your battling [Chaos] creature and its foe. End the battle.", Attack(1), "rzr rrr 0:0 3 5 gone"),
        (C, 0, [0; 2], "When I win a battle as the defender, score an extra card.", Defend(1), "rrr r-r 1:0 3 5 open"),
        (C, 0, [0; 2], "When I win a battle as the defender, score an extra card.", Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (R, 0, [0; 2], "When your opponent plays a creature, you may turn me face down. If you do, zap that creature.", Arrive(1), "rrr rNr 0:0 3 5 closed"),
        (R, 0, [0; 2], "When your opponent plays a creature, you may turn me face down. If you do, zap that creature.", Arrive(0), "rnr rrr 0:0 2 3 open"),
        (T, 0, [0; 2], "If it wins, put me in your hand.", Attack(1), "rzr r-r 1:0 4 5 hand"),
        (R, 0, [0; 2], "[Spend 4], Turn me face down >> Stun all zapped creatures, then zap all ready creatures.", Use, "zzz zzz 0:0 3 1 closed"),
        (R, 0, [0; 2], "[Spend 1], Turn me face down >> Destroy an opponent's creature with 1 or less attack or defense.", Use, "rrr rrr 0:0 3 4 closed"),
        (R, 0, [0; 2], "[Spend 1], Turn me face down >> Destroy an opponent's creature with 2 or less attack or defense.", Use, "rrr -rr 0:0 3 4 closed"),
        (C, 0, [0; 2], "[Spend 1], Zap me >> Choose one of my allies. Its foe attacks.", Use, "rzr rrr 0:0 3 4 zapped"),
        (R, 0, [0; 2], "When your opponent plays your [Chaos] creature's foe, if its defense is less than your creature's attack, stun that foe and turn me face down.", Arrive(1), "rrr rnr 0:0 3 5 open"),
    ]);
    let noisy = "When your opponent plays your [Chaos] creature's foe, if its defense is less than your creature's attack, stun that foe and turn me face down.";
    let mut table = Table::new(R, noisy, 0, [0; 2]);
    table.duel.things[table.mine[1]].turn = (1, 0);
    let new = table.play(Arrive(1));
    assert!(new.duel.things[new.duel.sides[1].field[1].unwrap()].stunned);
    // What it does when another takes its place.
    for (text, wanted) in [
        ("When you chase me, stun my foe.", "rnr rsr 0:0 2 3 gone"),
        ("When you chase me, put me in your hand.", "rnr rrr 0:0 3 3 hand"),
        ("When you chase me, gain a coin.", "rnr rrr 0:0 2 4 gone"),
        // "A chased creature is not destroyed."
        ("When I'm destroyed, put me in your hand.", "rnr rrr 0:0 2 3 gone"),
    ] {
        let shown = Table::new(C, text, 0, [0; 2]).standing().play(Arrive(0)).shows();
        assert_eq!(shown, wanted, "{text}");
    }
}

#[test]
fn only_a_destroyed_creature_is_one() {
    let cleaning = "When one of your creatures is destroyed, if I'm zapped, draw a card.";
    check(&[
        (R, 0, [0; 2], cleaning, Arrive(0), "rnr rrr 0:0 2 3 zapped"),
        (C, 0, [0; 2], "When I'm destroyed, put me in your hand.", Attack(-1), "r-r rrr 0:0 4 5 hand"),
    ]);
    // Nor is a resource one that is destroyed as a price.
    let mut table = Table::new(R, cleaning, 0, [0; 2]);
    let other = table.duel.sides[0].inventory[0];
    table.duel.things[other].known = Arc::new(card(98, R, [0; 3], [0; 4], "[Spend 0], Destroy me >> Gain a coin."));
    table.act(0, Act::Use(other, 0));
    assert_eq!(table.shows(), "rrr rrr 0:0 3 6 zapped");
}

#[test]
fn a_card_turned_face_down_waits_for_nothing() {
    let shard = "When you ready me, stun the foes of all your [Chaos] creatures, then turn me face down.";
    for (open, wanted) in [(true, "rrr sss 0:0 5 2 closed"), (false, "rrr rrr 0:0 5 2 closed")] {
        let mut table = Table::new(R, shard, 0, [0; 2]);
        (table.duel.things[table.card].zapped, table.duel.things[table.card].open) = (true, open);
        table.act(0, Act::End);
        table.act(1, Act::End);
        assert_eq!(table.shows(), wanted);
    }
}

#[test]
fn a_stunned_creature_is_hunted_past_and_not_attacked() {
    let greed = "When one of your creatures hunts, if I'm zapped, put its foe in its owner's hand.";
    let mut table = Table::new(R, greed, 0, [0; 2]);
    let foe = table.foes[1];
    (table.duel.things[foe].zapped, table.duel.things[foe].stunned) = (true, true);
    assert!(table.duel.may(0, Act::Attack(1)).is_err());
    // The computer sees the free way too.
    table.duel.stage = Stage::Go;
    assert_eq!(super::super::ai::choose(&table.duel, 0, 1), Some(Act::Hunt(1)));
    table.act(0, Act::Hunt(1));
    assert_eq!(table.shows(), "rzr r-r 1:0 3 5 zapped");
    // Nor does a card send its foe against it.
    let mut table = Table::new(C, "[Spend 0] >> My foe attacks.", 0, [0; 2]).standing();
    (table.duel.things[table.card].zapped, table.duel.things[table.card].stunned) = (true, true);
    table.act(0, Act::Use(table.card, 0));
    assert!(table.duel.battle.is_none());
}

/// Seen in recorded games of the original's own rules.
#[test]
fn the_originals_games_went_like_this() {
    // A card may order even a stunned foe to attack.
    let mut table = Table::new(C, "[Spend 0] >> My foe attacks.", 0, [0; 2]).standing();
    let foe = table.foes[1];
    (table.duel.things[foe].zapped, table.duel.things[foe].stunned) = (true, true);
    table.act(0, Act::Use(table.card, 0));
    assert_eq!(table.duel.battle.as_ref().map(|battle| battle.attacker), Some(foe));
    // Who is destroyed by the attacker's gems sets off nothing with its own.
    for (first, wanted) in [("[R]: If I'm attacking, destroy my foe.", 0), ("[R]: If I'm defending, destroy my foe.", 1)] {
        let mut table = Table::new(C, first, GEMS, [0; 2]).standing();
        table.duel.things[table.foes[1]].known = Arc::new(card(98, C, [2, 2, 2], [0; 4], "[R]: Score a card."));
        table = table.play(Attack(1));
        assert_eq!(table.duel.sides[1].score(), wanted, "{first}");
        // Nor is it told that it did.
        let told = format!("{} uses its power-up.", table.duel.known(table.foes[1]).card.title);
        assert_eq!(table.duel.log.contains(&told), wanted == 1, "{first}");
    }
    // Nobody pays to zap what is zapped, or for an attack on nobody.
    let mut table = Table::new(R, "[Spend 3] >> Zap me.", 0, [0; 2]);
    table.act(0, Act::Use(table.card, 0));
    table.duel.sides[0].coins = 5;
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_err());
    let mut table = Table::new(C, "[Spend 1], Zap me >> I attack.", 0, [0; 2]).standing();
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_ok());
    let gone = table.duel.sides[1].field[1].take().unwrap();
    table.duel.sides[1].deck.insert(0, gone);
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_err());
    // To stun is a choice.
    let mut table = Table::new(C, "When you play me, you may stun my foe.", 0, [0; 2]);
    table.answers = false;
    assert_eq!(table.play(Play).shows(), "rrr rrr 0:0 3 5 open");
    // So is to take a creature back, and a card that would not ask is not read.
    let mut table = Table::new(C, "[G]: You may put me in your hand.", GEMS, [0; 2]).standing();
    table.answers = false;
    assert_eq!(table.play(Attack(1)).shows(), "rzr r-r 1:0 3 5 zapped");
    assert_eq!(card(1, C, [1, 1, 1], [0; 4], "When you play me, you may draw a card.").unread.len(), 1);
    // What a win draws lies above the card that is scored for it.
    let mut table = Table::new(C, "When I win a battle, draw a card.", 0, [0; 2]).standing();
    let deck = &table.duel.sides[0].deck;
    // One is flipped before.
    let [scored, drawn] = [deck[deck.len() - 3], deck[deck.len() - 2]];
    table = table.play(Attack(1));
    assert_eq!((table.duel.sides[0].hand.last(), &table.duel.sides[0].piles[1]), (Some(&drawn), &vec![scored]));
    // More than eight cards are kept until the turn ends.
    let mut table = Table::new(C, "", 0, [0; 2]);
    table.duel.draw(0, 10 - table.duel.sides[0].hand.len());
    table.duel.act(0, Act::Go).unwrap();
    assert!(table.duel.ask.is_none());
    table.duel.act(0, Act::End).unwrap();
    assert_eq!((table.duel.ask.is_some(), table.duel.next()), (true, Some(0)));
    table.answer();
    assert_eq!((table.duel.sides[0].hand.len(), table.duel.next()), (8, Some(1)));
}

#[test]
fn a_creature_is_one_of_either_side() {
    let mut table = Table::new(C, "[Spend 1] >> Zap a creature.", 0, [0; 2]).standing();
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    assert_eq!(table.duel.ask.as_ref().unwrap().from.len(), 6);
}

#[test]
fn it_is_the_creature_that_was_named() {
    let boot = "Your attacking creature gets <b>+2 attack</b>.\n<i>Crush - </i> If it wins the battle by 4 or more, ready it.";
    let target = "Your defending creature gets <b>+3 defense</b>.\n<i>Crush - </i> If it wins by 4 or more, ready one of your other creatures.";
    let above = "Your battling [Nature] creature gets <b>+2 attack</b> and <b>+2 defense</b>.\n<i>Crush - </i> If it wins the battle by 4 or more, put me in your hand.";
    let driller = "[Stars 0], Zap me >> Your attacking [Chaos] creature gets +2 attack.\n<i>Crush</i> - If it wins by 4 or more, ready me.";
    let feral = "Your defending creature gets <b>+1 defense</b>.\nIf it's an Animal, stun its foe.";
    // The middle one of mine is zapped when it defends, so that "ready it" would show.
    for (text, what, wanted) in [(boot, Defend(4), "rzr r-r 0:0 3 5 gone"), (boot, Attack(2), "rrr r-r 1:0 3 5 gone")] {
        let mut table = Table::new(T, text, 0, [0; 2]);
        table.duel.things[table.mine[1]].zapped = matches!(what, Defend(_));
        assert_eq!(table.play(what).shows(), wanted);
    }
    let mut table = Table::new(T, target, 0, [0; 2]);
    table.duel.things[table.mine[0]].zapped = true;
    assert_eq!(table.play(Attack(4)).shows(), "zzr r-r 1:0 3 5 gone");
    check(&[
        (T, 0, [0; 2], above, Attack(4), "rzr r-r 1:0 3 5 gone"),
        (T, NATURE, [0; 2], above, Attack(4), "rzr r-r 1:0 4 5 hand"),
        (R, NATURE, [0; 2], driller, Attack(4), "rzr r-r 1:0 3 5 zapped"),
        (T, 0, [0; 2], feral, Attack(-1), "r-r rrr 0:0 3 5 gone"),
    ]);
}

#[test]
fn a_price_is_asked_for_what_it_buys() {
    let brawler = "When you play me you may zap me and pay 2 extra coins. If you do, all my allies get +2 defense until you ready me.";
    let mut table = Table::new(C, brawler, 0, [0; 2]);
    table.duel.act(0, Act::Play(table.card, 1)).unwrap();
    assert_eq!(table.duel.ask.as_ref().unwrap().what, "Zap it and pay 2 coins for this?");
    // It lends once, to those there and to one that comes later.
    table.answer();
    let new = table.duel.sides[0].hand[0];
    table.act(0, Act::Play(new, 0));
    assert_eq!([new, table.mine[2]].map(|id| table.duel.power(id).1), [4, 4]);
    // One that cannot be destroyed pays nothing.
    let hunter = "[Spend 0] >> You may destroy one of my allies. If you do, score a card.";
    let mut table = Table::new(C, hunter, 0, [0; 2]).standing();
    table.duel.things[table.mine[0]].shield = true;
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    assert_eq!(table.duel.ask.as_ref().unwrap().from, [table.mine[2]]);
    // Without a foe nobody can attack for the coin.
    let trainee = "When you play me, you may pay an extra coin. If you do, my foe attacks.";
    let mut table = Table::new(C, trainee, 0, [0; 2]);
    let gone = table.duel.sides[1].field[1].take().unwrap();
    table.duel.sides[1].deck.insert(0, gone);
    table.duel.act(0, Act::Play(table.card, 1)).unwrap();
    assert!(table.duel.ask.is_none());
}

#[test]
fn who_moves_a_creature_chooses_where() {
    let mut table = Table::new(C, "[Spend 0] >> Move me.", 0, [0; 2]).standing();
    for column in [0, 2] {
        let gone = table.duel.sides[0].field[column].take().unwrap();
        table.duel.sides[0].deck.insert(0, gone);
    }
    // The computer goes to the right, where nobody stands opposite, and not to the strong one on the left.
    table.duel.things[table.foes[0]].known = Arc::new(card(98, C, [2, 6, 6], [0; 4], ""));
    let gone = table.duel.sides[1].field[2].take().unwrap();
    table.duel.sides[1].deck.insert(0, gone);
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    let ask = table.duel.ask.clone().unwrap();
    assert_eq!((ask.spots(), &ask.from[..]), (Some(Spots::Field(table.card)), &[0, 2][..]));
    assert_eq!(super::super::ai::choose(&table.duel, 0, 1), Some(Act::Choose(Some(2))));
    table.duel.act(0, Act::Choose(Some(0))).unwrap();
    assert_eq!(table.duel.column(table.card), Some(0));
}

#[test]
fn nothing_is_asked_for_a_change_that_is_there_already() {
    let zap = "zap all opponent's creatures next to your creature's foe.";
    let stun = "stun an opponent's creature next to your creature's foe.";
    let destroy = "destroy an opponent's creature next to your creature's foe.";
    type Set = fn(&mut Thing);
    // What a card does for the battle only is over by then.
    let safe: Set = |one| one.known = Arc::new(card(97, C, [2, 2, 2], [0; 4], "I can't be destroyed."));
    let rows: [(&str, Set); 3] = [(zap, |one| one.zapped = true), (stun, |one| one.stunned = true), (destroy, safe)];
    for (does, set) in rows {
        // Both neighbours are so already, or only one of them.
        for (count, open) in [(2, true), (1, false)] {
            let text = format!("When your creature wins a battle, you may turn me face down. If you do, {does}");
            let mut table = Table::new(R, &text, 0, [0; 2]);
            for foe in [table.foes[0], table.foes[2]].into_iter().take(count) {
                set(&mut table.duel.things[foe]);
            }
            let table = table.play(Attack(4));
            assert_eq!(table.duel.things[table.card].open, open, "{count}: {does}");
        }
    }
}

#[test]
fn a_price_may_name_who_pays_it() {
    let shot = |sphere: &str| {
        format!("[Spend 2], Zap one of your creatures, turn me face down >> Destroy an opponent's scored card (or two opponent's scored cards, if you zapped a [{sphere}] creature).")
    };
    check(&[
        (R, 0, [0, 3], &shot("Machine"), Use, "zrr rrr 0:2 3 3 closed"),
        (R, 0, [0, 3], &shot("Chaos"), Use, "zrr rrr 0:1 3 3 closed"),
        (R, 0, [0, 2], "[Spend 4], Zap one of your Animals, turn me face down >> Destroy an opponent's creature and an opponent's scored card.", Use, "zrr -rr 0:1 3 1 closed"),
        (R, 0, [0; 2], "[Spend 1], Zap one of your Animals, turn me face down >> Score a card.", Use, "zrr rrr 1:0 3 4 closed"),
        (C, 0, [0; 2], "[Spend 3], Destroy one of my allies >> Score a card.", Use, "-rr rrr 1:0 3 2 open"),
        (C, 0, [0; 2], "[Spend 0], Discard two [Chaos] cards >> Destroy an opponent's creature.", Use, "rrr -rr 0:0 1 5 open"),
        (R, 0, [0; 2], "[Spend 1], Discard a creature, turn me face down >> Draw two cards.", Use, "rrr rrr 0:0 4 4 closed"),
        (C, 0, [0; 2], "[Spend 2], Choose one of my allies >> Its foe attacks.", Use, "rrr rrr 0:0 3 3 open"),
        (C, 0, [0; 2], "[Stars 0], Zap one of my allies >> Ready me.", Attack(1), "zrr r-r 1:0 3 5 open"),
        (T, 0, [0; 2], "Choose one of your attacking creature's allies. Add the attack of that ally to your attacking creature. Put that ally in your hand.", Attack(-1), "-zr r-r 1:0 4 5 gone"),
        (T, 0, [0; 2], "Choose one of your attacking creature's ready allies. Zap that ally and add its attack to your attacking creature.", Attack(-1), "zzr r-r 1:0 3 5 gone"),
    ]);
    // Without enough to give it cannot be used.
    let mut table = Table::new(C, "[Spend 0], Discard two [Nature] cards >> Destroy an opponent's creature.", 0, [0; 2]).standing();
    assert!(table.duel.act(0, Act::Use(table.card, 0)).is_err());
    // Which pile a scored card is taken from is a question.
    let mut table = Table::new(C, "[Spend 0] >> Destroy an opponent's scored card.", 0, [0, 1]).standing();
    let id = table.duel.sides[1].deck.pop().unwrap();
    table.duel.sides[1].piles[2].push(id);
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    let ask = table.duel.ask.clone().unwrap();
    assert_eq!((ask.spots(), &ask.from[..]), (Some(Spots::Piles), &[4, 5][..]));
    table.duel.act(0, Act::Choose(Some(5))).unwrap();
    assert_eq!(table.duel.sides[1].piles.each_ref().map(Vec::len), [0, 1, 0]);
}

#[test]
fn the_strength_of_another_is_added() {
    let rows: &[(Kind, i32, usize, &str, Move, (i32, i32))] = &[
        (C, 0, 0, "[Stars 0], Zap me >> Add my attack and defense to my battling ally.", Attack(1), (5, 4)),
        (C, 0, 0, "[Stars 0], Zap me >> Add my attack to my attacking ally.", Attack(1), (5, 2)),
        (C, 0, 0, "[Stars 0], Zap me >> Add my attack to my attacking ally.", Defend(1), (2, 3)),
        (C, 0, 0, "[Stars 0] >> Add my defense to my defending ally.", Defend(1), (2, 5)),
        // Not to itself.
        (C, 0, 1, "[Stars 0] >> Add my defense to my defending ally.", Defend(1), (2, 3)),
        (C, GEMS, 0, "[Stars 0], Discard a creature >> Add its gems to my attacking ally's attack.", Attack(1), (5, 2)),
        (C, GEMS, 1, "[Stars 0], Discard a creature >> Add its gems to my attack. You can't do this unless I'm attacking.", Attack(1), (5, 2)),
        (C, GEMS, 1, "[Stars 0], Discard a creature >> Add its gems to my attack. You can't do this unless I'm attacking.", Defend(1), (2, 3)),
        (T, 0, 1, "Add the attack and defense of one of its allies to your battling creature.", Attack(1), (5, 4)),
        (T, 0, 1, "Add the attack of one of your allies to your attacking creature.", Attack(1), (5, 2)),
        (T, 0, 1, "Choose one of your defending [Chaos] creature's allies. Add the defense of that ally to your defending creature.", Defend(1), (2, 5)),
        (T, NATURE, 1, "Choose one of your defending [Chaos] creature's allies. Add the defense of that ally to your defending creature.", Defend(1), (2, 3)),
        (T, GEMS, 1, "Choose one of your resources. Add its gems to the defense of your defending creature, then turn it face down.", Defend(1), (2, 5)),
        (R, 0, 1, "[Stars 1], Discard a card, zap me >> Add your defending creature's cost to its defense. At the end of the battle, turn me face down.", Defend(1), (2, 5)),
        (T, 0, 1, "If you have at least two Items in play, reverse your creature's attack and defense.", Attack(1), (3, 2)),
        (T, 0, 1, "Reverse your creature's attack and defense.", Attack(1), (2, 3)),
    ];
    let mut wrong = Vec::new();
    for (kind, cast, column, text, what, wanted) in rows {
        let table = Table::new(*kind, text, *cast, [0; 2]);
        let table = if *kind == C { table.at(*column) } else { table };
        let shown = table.play(*what).power[0];
        if shown != *wanted {
            wrong.push(format!("{shown:?} instead of {wanted:?}: {text}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    let nap = "[Spend 2], Zap me, zap one of your creatures >> Add that creature's attack to all your other creatures until the end of the turn.";
    let table = Table::new(R, nap, 0, [0; 2]).play(Use);
    assert_eq!(table.mine.map(|id| table.duel.power(id)), [(2, 2), (4, 2), (4, 2)]);
}

#[test]
fn flipped_cards_are_taken_or_counted() {
    let guard = "[Spend 1], Zap me >> Flip a card and put it in your hand. If it had at least three gems, destroy me.";
    let target = "[Spend 2], Discard a card, flip a card >> If you flipped [RG], destroy an opponent's creature with 4 defense or less and turn me face down.";
    let baron = "[Stars 0] >> If you flip two gems in this battle, score an extra card.";
    check(&[
        (R, 0, [0; 2], "[Spend 2], Turn me face down >> Flip three cards. Put all the creatures you flipped in your hand.", Use, "rrr rrr 0:0 6 3 closed"),
        (R, GEMS, [0; 2], "[Spend 2], Turn me face down >> Flip two cards. Put any card that you flipped with [RG] in your hand.", Use, "rrr rrr 0:0 5 3 closed"),
        (R, GEMS, [0; 2], "[Spend 2], Turn me face down >> Flip two cards. Put any card that you flipped with [RR] in your hand.", Use, "rrr rrr 0:0 3 3 closed"),
        (C, NATURE, [0; 2], "[Spend 0] >> Flip a card and put it in your hand. If you flipped a [Nature] card, draw an extra card.", Use, "rrr rrr 0:0 5 5 open"),
        (C, 0, [0; 2], "[Spend 0] >> Flip a card and put it in your hand. If you flipped a [Nature] card, draw an extra card.", Use, "rrr rrr 0:0 4 5 open"),
        (R, GEMS, [0; 2], guard, Use, "rrr rrr 0:0 4 4 zapped"),
        (R, GEMS, [0; 2], &guard.replace("three", "two"), Use, "rrr rrr 0:0 4 4 gone"),
        (R, GEMS, [0; 2], target, Use, "rrr -rr 0:0 2 3 closed"),
        (R, 0, [0; 2], target, Use, "rrr rrr 0:0 2 3 open"),
        // By what is flipped in a battle: two gems on each side.
        (C, GEMS, [0; 2], baron, Attack(1), "rzr r-r 2:0 3 5 zapped"),
        (C, 0, [0; 2], baron, Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (C, GEMS, [0; 2], "[R]: Draw a card for each [R] you flipped, then discard a card.", Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (C, GEMS, [0; 2], "[RG]: Score a card for each [RG] you flip.", Attack(1), "rzr r-r 2:0 3 5 zapped"),
        (C, GEMS, [0; 2], "If you flip more than two gems while I'm battling, destroy me.", Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (C, GEMS, [0; 2], "If you flip more than 1 gems while I'm battling, destroy me.", Attack(1), "r-r rrr 0:0 3 5 gone"),
    ]);
    // By the two gems of its one flip, or of three flips.
    let rows: &[(&str, &str, (i32, i32))] = &[
        ("[G]: I get +2 attack and +1 defense for each [G] you flipped.", "", (6, 3)),
        ("[G]: I get +2 attack and +1 defense for each [G] you flipped.", "[Stars 0] >> Change each gem on all cards you flip in the battle to [R].", (4, 2)),
        ("[RR]: I get +3 attack and +3 defense for each [RR] you flipped.", "[Stars 0] >> Change each gem on all cards you flip in the battle to [R].", (7, 5)),
        ("[G]: I get +2 attack and +1 defense for each [G] you flipped.", "Flip an extra card for my battling [Chaos] allies.", (10, 4)),
        ("[G]: I get +2 attack and +1 defense for each [G] you flipped.", "Flip an extra card for my battling [Nature] allies.", (6, 3)),
    ];
    for (mine, beside, wanted) in rows {
        let mut table = Table::new(C, mine, GEMS, [0; 2]).standing();
        table.duel.things[table.mine[0]].known = Arc::new(card(98, C, [2; 3], [0; 4], beside));
        table.duel.act(0, Act::Attack(1)).unwrap();
        if beside.starts_with('[') {
            table.duel.act(0, Act::Use(table.mine[0], 0)).unwrap();
            table.duel.act(1, Act::Pass).unwrap();
            table.duel.act(0, Act::Pass).unwrap();
        } else {
            table.duel.act(0, Act::Pass).unwrap();
            table.duel.act(1, Act::Pass).unwrap();
        }
        assert_eq!(table.duel.power(table.card), *wanted, "{mine} / {beside}");
    }
    let honor = "Flip a card. If you flipped a creature, add its attack to your attacking creature.";
    assert_eq!(Table::new(T, honor, 0, [0; 2]).play(Attack(1)).power[0], (5, 2));
}

#[test]
fn creatures_are_played_for_free() {
    let help = "[Spend 0], Turn me face down >> Zap one of your Heroes. Then take a creature from your discard pile and play it for free. You can't do this unless you have a Hero in play.";
    let hive = "When one of your creatures is destroyed, you may turn me face down. If you do, play a cost 2 creature into the same space for free.";
    let elite = "[Y]: Draw a card.\n[R]: If you have an empty space, flip a card. If it's a creature, play it into that space for free. At the end of the turn, destroy it.";
    let crush = "<i>Crush - </i> If your attacking creature wins by 4 or more, you may take a cost 1 or 2 creature from your discard pile and play it into an empty space for free.";
    // One lies in the discard pile, and my right column may be empty.
    let rows: &[(Kind, i32, bool, &str, Move, &str)] = &[
        (R, 0, false, "[Spend 1], Turn me face down >> Play a cost 2 creature for free.", Use, "nrr rrr 0:0 2 4 closed"),
        (R, 0, false, "[Spend 1], Turn me face down >> Play a cost 2 Animal for free.", Use, "nrr rrr 0:0 2 4 closed"),
        (R, HEROIC, false, help, Use, "nrr rrr 0:0 3 5 closed"),
        (R, 0, false, hive, Attack(-1), "rnr rrr 0:0 2 5 closed"),
        (C, 0, true, "When I'm destroyed, you may play a cost 1 or 2 creature into another empty space for free.", Attack(-1), "r-n rrr 0:0 2 5 gone"),
        (C, GEMS, true, "[G]: You may play a cost 2 creature into an empty space for free.", Attack(1), "rzn r-r 1:0 2 5 zapped"),
        (C, GEMS, false, "[G]: You may play a cost 2 creature into an empty space for free.", Attack(1), "rzr r-r 1:0 3 5 zapped"),
        (C, GEMS, true, "[G]: Take a cost 2 [Chaos] creature from your discard pile and play it into an empty space for free.", Attack(1), "rzn r-r 1:0 3 5 zapped"),
        (C, GEMS, true, "[G]: Take a cost 1 [Chaos] creature from your discard pile and play it into an empty space for free.", Attack(1), "rz- r-r 1:0 3 5 zapped"),
        (T, 0, true, crush, Attack(4), "rzn r-r 1:0 3 5 gone"),
        (T, 0, true, crush, Attack(3), "rz- r-r 1:0 3 5 gone"),
        (C, GEMS, true, elite, Attack(1), "rzn r-r 1:0 3 5 zapped"),
    ];
    let mut wrong = Vec::new();
    for (kind, cast, free, text, what, wanted) in rows {
        let mut table = Table::new(*kind, text, *cast, [0; 2]);
        table = if *kind == C { table.standing() } else { table };
        let id = table.duel.sides[0].deck.remove(0);
        table.duel.sides[0].discard.push(id);
        if *free {
            let gone = table.duel.sides[0].field[2].take().unwrap();
            table.duel.sides[0].deck.insert(0, gone);
        }
        let table = table.play(*what);
        if table.shows() != *wanted {
            wrong.push(format!("{} instead of {wanted}: {text}", table.shows()));
        }
        if text == &elite {
            let mut table = table;
            table.act(0, Act::End);
            assert_eq!(table.duel.sides[0].field[2], None, "only until the end of the turn");
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    // Up to three, each into any space; and a hero stands only once.
    let shard = "When you ready me, play up to three cost 1 or 2 [Chaos] creatures for free, then turn me face down.";
    let mut table = Table::new(R, shard, 0, [0; 2]);
    table.duel.things[table.card].zapped = true;
    table.act(0, Act::End);
    table.act(1, Act::End);
    assert_eq!(table.shows(), "nrr rrr 0:0 2 2 closed", "each time into the first column");
    let mut table = Table::new(R, "[Spend 1], Turn me face down >> Play a cost 2 creature for free.", HEROIC, [0; 2]);
    for id in table.duel.sides[0].hand.clone() {
        table.duel.things[id].known = table.duel.things[table.mine[1]].known.clone();
    }
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    table.duel.act(0, Act::Choose(Some(table.duel.sides[0].hand[0]))).unwrap();
    assert_eq!(table.shows(), "rnr rrr 0:0 2 4 closed");
    // A closed card makes room for a resource.
    let brix = "[Spend 1] >> Destroy a random face-down card in your inventory and play a resource.";
    let mut table = Table::new(C, brix, 0, [0; 2]).standing();
    let (closed, tool) = (table.duel.sides[0].inventory[0], table.duel.sides[0].hand[0]);
    table.duel.things[tool].known = Arc::new(card(98, R, [0; 3], [0; 4], ""));
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_err(), "nothing lies face down");
    table.duel.things[closed].open = false;
    table.act(0, Act::Use(table.card, 0));
    assert_eq!((&table.duel.sides[0].inventory[..], table.duel.sides[0].coins), (&[tool][..], 4));
    assert!(table.duel.things[tool].open && table.duel.sides[0].discard.contains(&closed));
}

#[test]
fn scored_cards_change_their_pile_and_creatures_are_scored() {
    check(&[
        (C, GEMS, [0; 2], "[G]: If I'm attacking, you may score me.", Attack(1), "r-r rrr 1:0 3 5 closed"),
        (C, GEMS, [0; 2], "[G]: If I'm attacking, you may score me.", Defend(1), "rrr r-r 0:0 3 5 open"),
        (T, 0, [0; 2], "Score your attacking creature.", Attack(1), "r-r rrr 1:0 3 5 gone"),
        (T, 0, [0; 2], "Score your attacking creature.", Defend(1), "rrr r-r 0:0 3 5 gone"),
        (C, GEMS, [0; 2], "[G]: You may score any or all of my allies.", Attack(1), "-z- r-r 3:0 3 5 zapped"),
    ]);
    let piles = |table: &Table| [0, 1].map(|side| table.duel.sides[side].piles.each_ref().map(Vec::len));
    let apron = "[Spend 0], Turn me face down >> Move a scored card to one of its owner's other score piles.";
    // Mine first; else the one pile there is, to the first of the two others.
    for (scored, wanted) in [([1, 2], [[1, 0, 0], [0, 2, 0]]), ([0, 2], [[0; 3], [1, 1, 0]])] {
        assert_eq!(piles(&Table::new(R, apron, 0, scored).play(Use)), wanted);
    }
    let mut table = Table::new(R, apron, 0, [1, 2]);
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    assert_eq!(table.duel.ask.as_ref().unwrap().from, [1, 4]);
    table.duel.act(0, Act::Choose(Some(4))).unwrap();
    let ask = table.duel.ask.clone().unwrap();
    assert_eq!((ask.spots(), &ask.from[..]), (Some(Spots::Piles), &[3, 5][..]));
    table.duel.act(0, Act::Choose(Some(5))).unwrap();
    assert_eq!(piles(&table), [[0, 1, 0], [0, 1, 1]]);
    let rider = "When you play me, you may move one of your scored cards to one of your other score piles.";
    for (answers, wanted) in [(true, [1, 0, 0]), (false, [0, 1, 0])] {
        let mut table = Table::new(C, rider, 0, [1, 2]);
        table.answers = answers;
        assert_eq!(piles(&table.play(Play)), [wanted, [0, 2, 0]]);
    }
    assert!(Table::new(C, rider, 0, [0, 2]).play(Play).duel.ask.is_none());
    let dwarf = "When you score a card, if I'm zapped, you may put that card in any of your score piles.";
    for (answers, wanted) in [(true, [1, 0, 0]), (false, [0, 1, 0])] {
        let mut table = Table::new(R, dwarf, 0, [0; 2]);
        table.answers = answers;
        assert_eq!(piles(&table.play(Hunt(0)))[0], wanted);
    }
}

#[test]
fn cards_are_looked_at_and_put_back() {
    let deck = |table: &Table, count: usize| table.duel.sides[0].deck.iter().rev().take(count).copied().collect::<Vec<Id>>();
    // The top card stays, or is discarded.
    let talk = "Look at the top card of your deck. Then either put it back or put it in your discard pile.";
    for answers in [true, false] {
        let mut table = Table::new(T, talk, 0, [0; 2]);
        table.answers = answers;
        let top = deck(&table, 1)[0];
        table.act(0, Act::Attack(1));
        table.act(0, Act::Trick(table.card));
        assert_eq!((table.duel.sides[0].discard.contains(&top), deck(&table, 1)[0] == top), (answers, !answers));
    }
    // In any order: the third, then the first; four with a Hero.
    let hard = "[Stars 1], Turn me face down >> Look at the top two cards of your deck (or four cards, if your Hero is battling) and put them back in any order.";
    for (cast, count) in [(0, 2), (HEROIC, 4)] {
        let mut table = Table::new(R, hard, cast, [0; 2]);
        table.act(0, Act::Attack(1));
        let before = deck(&table, 5);
        table.duel.act(0, Act::Use(table.card, 0)).unwrap();
        while let Some(ask) = table.duel.ask.clone() {
            assert!(before[..count].contains(ask.from.last().unwrap()));
            table.duel.act(0, Act::Choose(ask.from.last().copied())).unwrap();
        }
        let wanted: Vec<Id> = before[..count].iter().rev().chain(&before[count..]).copied().collect();
        assert_eq!(deck(&table, 5), wanted);
    }
    // Either deck is seen and stays as it is.
    let mut table = Table::new(C, "[Spend 0], Zap me >> Look at the top card of any deck.", 0, [0; 2]).standing();
    table.duel.act(0, Act::Use(table.card, 0)).unwrap();
    assert_eq!(table.duel.ask.as_ref().map(|ask| (ask.spots(), ask.from.clone())), Some((Some(Spots::Decks), vec![0, 1])));
    table.duel.act(0, Act::Choose(Some(1))).unwrap();
    let theirs = table.duel.sides[1].deck.last().copied().unwrap();
    assert_eq!(table.duel.ask.as_ref().unwrap().from, [theirs]);
    table.answer();
    assert_eq!(table.duel.sides[1].deck.last(), Some(&theirs));
    // From the hand onto the deck.
    let cog = "[Stars 0], Reveal a resource from your hand, turn me face down >> Put that resource on top of your deck.";
    let mut table = Table::new(R, cog, 0, [0; 2]);
    table.act(0, Act::Attack(1));
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_err(), "no resource to show");
    let tool = table.duel.sides[0].hand[1];
    table.duel.things[tool].known = Arc::new(card(98, R, [0; 3], [0; 4], ""));
    table.act(0, Act::Use(table.card, 0));
    assert_eq!((deck(&table, 1), table.duel.sides[0].hand.len()), (vec![tool], 2));
    check(&[
        (C, 0, [0; 2], "[Spend 0] >> Draw three cards, then put any number of cards from your hand on top of your deck.", Use, "rrr rrr 0:0 0 5 open"),
        (T, 0, [0; 2], "Draw a card. Then put any card from your hand on top of your deck.", Attack(1), "rzr r-r 1:0 3 5 gone"),
        (C, 0, [0; 2], "[Stars 0], Zap me >> Put a card from your hand on top of your deck.", Defend(1), "rzr r-r 0:0 2 5 zapped"),
        (T, 0, [0; 2], "Reveal a resource from your hand, then put it on top of your deck.", Attack(1), "rzr r-r 1:0 3 5 gone"),
    ]);
    let table = Table::new(T, "Look at your opponent's hand. Put any card from there on top of your opponent's deck.", 0, [0; 2]);
    let first = table.duel.sides[1].hand[0];
    let table = table.play(Attack(1));
    assert!(!table.duel.sides[1].hand.contains(&first));
}

#[test]
fn two_change_places() {
    let field = |table: &Table, side: usize| table.duel.sides[side].field.map(|id| [table.mine, table.foes][side].iter().position(|one| id == Some(*one)));
    let straight = [Some(0), Some(1), Some(2)];
    let first = [Some(1), Some(0), Some(2)];
    for (kind, text, wanted) in [
        (C, "[Spend 1] >> Swap two of your opponent's creatures.", [straight, first]),
        (R, "[Spend 1], Turn me face down >> Swap two of your creatures.", [first, straight]),
        (C, "[Spend 0] >> Move me (or swap me with an ally, if there are no empty spaces).", [first, straight]),
    ] {
        let table = Table::new(kind, text, 0, [0; 2]);
        let table = if kind == C { table.standing() } else { table };
        let table = table.play(Use);
        assert_eq!([0, 1].map(|side| field(&table, side)), wanted, "{text}");
    }
    let mut table = Table::new(C, "[Spend 1] >> Swap two of your opponent's creatures.", 0, [0; 2]).standing();
    for column in [0, 1] {
        table.duel.sides[1].field[column] = None;
    }
    assert!(table.duel.act(0, Act::Use(table.card, 0)).is_err(), "it takes two");
}

#[test]
fn a_trickster_is_met_with_attack() {
    // The foe has 1 attack and 5 defense, mine attacks with 2.
    for (text, wanted) in [("<link target=\"msg:22927\">Trickster</link>", "rzr r-r 1:0 3 5 zapped"), ("", "r-r rrr 0:0 3 5 gone")] {
        let mut table = Table::new(C, text, 0, [0; 2]).standing();
        table.duel.things[table.foes[1]].turn = (-1, 3);
        assert_eq!(table.play(Attack(0)).shows(), wanted);
    }
}

#[test]
fn one_creature_or_two_of_a_kind_get_ready() {
    let gorg = "When I win a battle, ready one of your zapped creatures or two of your zapped Chugawug creatures.";
    for (chugawugs, wanted) in [(true, "rzr r-r 1:0 3 5 zapped"), (false, "rzz r-r 1:0 3 5 zapped")] {
        let mut table = Table::new(C, gorg, 0, [0; 2]).standing();
        for at in [0, 2] {
            let mut known = card(98, C, [2; 3], [0; 4], "");
            if chugawugs {
                known.card.sorts = vec![90006];
            }
            table.duel.things[table.mine[at]].known = Arc::new(known);
            table.duel.things[table.mine[at]].zapped = true;
        }
        assert_eq!(table.play(Attack(1)).shows(), wanted);
    }
}

#[test]
fn some_cards_change_the_rules() {
    // My creatures are zapped, and it is the other side's turn that ends.
    let ready = |kind: Kind, text: &str, side: usize, scored: [usize; 2]| {
        let mut table = Table::new(kind, text, 0, scored);
        table = if kind == C { table.standing() } else { table };
        for id in table.mine.into_iter().chain(table.foes) {
            table.duel.things[id].zapped = true;
        }
        table.duel.things[table.card].zapped = true;
        table.duel.active = 1 - side;
        table.act(1 - side, Act::End);
        [0, 1].map(|side| table.shows().split(' ').nth(side).unwrap().to_owned())
    };
    let foreman = "Collect 3: My foe can't be readied during the Ready Phase.";
    let trap = "[Spend 3], Zap me >> While I'm zapped, your opponent's creatures can't be readied during the Ready Phase. When you ready me, turn me face down.";
    let derby = "Each player readies only one creature during his Ready Phase.";
    for (kind, text, side, scored, wanted) in [
        (C, foreman, 1, [3, 0], ["zzz", "rzr"]),
        (C, foreman, 1, [2, 0], ["zzz", "rrr"]),
        (R, trap, 1, [0; 2], ["zzz", "zzz"]),
        (R, trap, 0, [0; 2], ["rrr", "zzz"]),
        (C, derby, 0, [0; 2], ["rzz", "zzz"]),
        (C, derby, 1, [0; 2], ["zzz", "rzz"]),
    ] {
        assert_eq!(ready(kind, text, side, scored), wanted, "{text}");
    }
    let demon = "My foes are played zapped and can't be readied during the Ready Phase.";
    check(&[
        (C, 0, [0; 2], demon, Arrive(1), "rrr rNr 0:0 3 5 open"),
        (C, 0, [0; 2], demon, Arrive(0), "rnr rrr 0:0 2 3 gone"),
        (R, 0, [0; 2], "[Spend 0] >> Zap me.\nWhile I'm zapped, your opponent's creatures are played zapped.", Arrive(1), "rrr rnr 0:0 3 5 open"),
        (R, 0, [0; 2], trap, Use, "rrr rrr 0:0 3 2 zapped"),
        // Two and two with a card's help: a tie.
        (C, 0, [0; 2], "Your creatures aren't destroyed if they tie in a battle.", Attack(0), "rzr r-r 0:0 3 5 zapped"),
        (T, 0, [0; 2], "Your battling creature isn't destroyed if it ties in the battle.", Attack(0), "rzr r-r 0:0 3 5 gone"),
        (T, 0, [0; 2], "Your battling creature isn't destroyed if it ties in the battle.", Attack(-1), "r-r rrr 0:0 3 5 gone"),
        (C, 0, [0; 2], "I don't score any cards when I hunt.", Hunt(0), "rzr r-r 0:0 3 5 zapped"),
    ]);
    // Past a foe, and not against it.
    let mut table = Table::new(R, "While I'm zapped, each of your creatures can hunt (but not attack) if it has a foe.", 0, [0; 2]);
    table.duel.stage = Stage::Go;
    assert!(table.duel.may(0, Act::Hunt(1)).is_err());
    table.duel.things[table.card].zapped = true;
    assert!(table.duel.may(0, Act::Attack(1)).is_err());
    table.act(0, Act::Hunt(1));
    assert_eq!(table.shows(), "rzr rrr 1:0 3 5 zapped");
    let pool = "[Spend 5], Zap me >> While I'm zapped, your creature's foes can't attack. When you ready me, turn me face down.";
    let mut table = Table::new(R, pool, 0, [0; 2]);
    table.act(0, Act::Use(table.card, 0));
    table.act(0, Act::End);
    table.duel.stage = Stage::Go;
    assert!(table.duel.may(1, Act::Attack(1)).is_err() && table.duel.may(1, Act::Hunt(1)).is_err());
    // The other's power-up is silent, not its gems.
    for (text, defense) in [("My foe can't use his power-ups.", 4), ("", 7)] {
        let mut table = Table::new(C, text, GEMS, [0; 2]).standing();
        table.duel.things[table.foes[1]].known = Arc::new(card(98, C, [2; 3], [0; 4], "[R]: +3 defense."));
        table.duel.act(0, Act::Attack(1)).unwrap();
        table.duel.act(0, Act::Pass).unwrap();
        table.duel.act(1, Act::Pass).unwrap();
        assert_eq!(table.duel.power(table.foes[1]).1, defense);
    }
}

#[test]
fn a_card_may_step_in() {
    let wolf = "When one of my zapped allies is about to be destroyed, stun it instead.";
    let arctic = "When one of my allies is about to be destroyed, you may zap me instead.";
    let run = "When one of your creatures is about to be destroyed, you may turn me face down. If you do, put that creature in your hand instead.";
    let good = "When your attacking creature is about to be destroyed, you may discard a card and turn me face down. If you do, score that creature instead.";
    let nogg = "When one of your creatures is about to be destroyed, you may discard a creature instead.";
    let gloom = "When I'm about to be destroyed, you may discard a creature instead.";
    let fang = "When one of your creatures is about to be destroyed, you may destroy a card in my score pile instead.";
    let stone = "Whenever one of your creatures is about to be destroyed, you may destroy one of your other resources instead.";
    let mage = "When an opponent's creature is about to be stunned, you may zap me. If you do, destroy that creature instead.";
    let captain = "Collect 1: When an opponent's creature is about to be stunned, you may discard a card. If you do, destroy it instead.";
    let shift = "When one of your creatures is about to be stunned, you may turn me face down. If you do, ready that creature instead.";
    // What the card is, where it stands, what my middle one does, and what comes of yes and of no. The trick stuns or
    // destroys.
    let stun = Some("Stun an opponent's creature.");
    let own = Some("Stun your battling creature and its foe.");
    type Row<'a> = (&'a str, Option<usize>, [usize; 2], Option<&'a str>, Move, &'a str, &'a str);
    let rows: &[Row] = &[
        (wolf, Some(0), [0; 2], None, Attack(-1), "rsr rrr 0:0 3 5 open", "rsr rrr 0:0 3 5 open"),
        (wolf, Some(0), [0; 2], None, Defend(-1), "r-r rzr 0:1 3 5 open", "r-r rzr 0:1 3 5 open"),
        (arctic, Some(0), [0; 2], None, Attack(-1), "zzr rrr 0:0 3 5 zapped", "r-r rrr 0:0 3 5 open"),
        (arctic, Some(1), [0; 2], None, Attack(-1), "r-r rrr 0:0 3 5 gone", "r-r rrr 0:0 3 5 gone"),
        (run, None, [0; 2], None, Attack(-1), "r-r rrr 0:0 4 5 closed", "r-r rrr 0:0 3 5 open"),
        (good, None, [0; 2], None, Attack(-1), "r-r rrr 1:0 2 5 closed", "r-r rrr 0:0 3 5 open"),
        (good, None, [0; 2], None, Defend(-1), "r-r rzr 0:1 3 5 open", "r-r rzr 0:1 3 5 open"),
        (nogg, Some(0), [0; 2], None, Attack(-1), "rzr rrr 0:0 2 5 open", "r-r rrr 0:0 3 5 open"),
        (gloom, Some(1), [0; 2], None, Attack(-1), "rzr rrr 0:0 2 5 zapped", "r-r rrr 0:0 3 5 gone"),
        (fang, Some(1), [2, 0], None, Attack(-1), "rzr rrr 1:0 3 5 zapped", "r-r rrr 2:0 3 5 gone"),
        (fang, Some(0), [2, 0], None, Attack(-1), "r-r rrr 2:0 3 5 open", "r-r rrr 2:0 3 5 open"),
        (stone, None, [0; 2], None, Attack(-1), "rzr rrr 0:0 3 5 open", "r-r rrr 0:0 3 5 open"),
        (mage, Some(0), [0; 2], stun, Attack(1), "zzr --r 1:0 2 5 zapped", "rzr s-r 1:0 2 5 open"),
        (captain, Some(1), [1, 0], stun, Attack(1), "rzr --r 2:0 1 5 zapped", "rzr s-r 2:0 2 5 zapped"),
        (captain, Some(1), [0, 0], stun, Attack(1), "rzr s-r 1:0 2 5 zapped", "rzr s-r 1:0 2 5 zapped"),
        (shift, None, [0; 2], own, Attack(1), "rrr r-r 1:0 2 5 closed", "rsr r-r 1:0 2 5 open"),
    ];
    let mut wrong = Vec::new();
    for (text, column, scored, trick, what, yes, no) in rows {
        for (answers, wanted) in [(true, yes), (false, no)] {
            let mut table = Table::new(if column.is_some() { C } else { R }, text, 0, *scored);
            table = if let Some(column) = column { table.at(*column) } else { table };
            table.answers = answers;
            let shown = match trick {
                None => table.play(*what).shows(),
                Some(trick) => {
                    let id = table.duel.sides[0].hand[0];
                    table.duel.things[id].known = Arc::new(card(98, T, [0; 3], [0; 4], trick));
                    table.duel.things[table.mine[1]].turn = (1, 0);
                    table.act(0, Act::Attack(1));
                    table.act(0, Act::Trick(id));
                    while let Some(side) = table.duel.next().filter(|_| table.duel.battle.is_some()) {
                        let act = if table.duel.battle.as_ref().is_some_and(|battle| battle.shown) { Act::Settle } else { Act::Pass };
                        table.act(side, act);
                    }
                    table.shows()
                }
            };
            if shown != *wanted {
                wrong.push(format!("{shown} instead of {wanted}: {answers} {text}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn another_may_meet_the_attack_or_make_room() {
    // Who of mine is attacked in the middle, and where the two stand then.
    let trainee = "When I'm about to be attacked, you may discard a card. If you do, swap me with one of my allies.";
    let patrol = "When I'm about to be attacked, you may swap me with one of my allies.";
    let ty = "When one of my allies is about to be attacked, if I'm not stunned, you may discard a card. If you do, swap me with that ally.";
    let stale = "When one of your [Chaos] creatures is about to be attacked, you may turn me face down. If you do, swap that creature with one of your other [Chaos] creatures.";
    for (text, column, hand) in [(trainee, Some(1), 2), (patrol, Some(1), 3), (ty, Some(0), 2), (stale, None, 3)] {
        for (answers, stunned) in [(true, false), (false, false), (true, true)] {
            let mut table = Table::new(if column.is_some() { C } else { R }, text, 0, [0; 2]);
            table = if let Some(column) = column { table.at(column) } else { table };
            table.answers = answers;
            if stunned && column == Some(0) {
                table.duel.things[table.card].stunned = true;
            }
            (table.duel.active, table.duel.stage) = (1, Stage::Go);
            table.act(1, Act::Attack(1));
            let swaps = answers && !(stunned && column == Some(0));
            let battle = table.duel.battle.as_ref().unwrap();
            assert_eq!(battle.defender, table.mine[if swaps { 0 } else { 1 }], "{text}");
            assert_eq!(table.duel.sides[0].hand.len(), if swaps { hand } else { 3 });
        }
    }
    let racer = "When you're about to chase me, you may move me instead.";
    let gloam = "When you're about to chase a creature, you may turn me face down. If you do, score that creature instead.";
    for (text, standing, answers, wanted) in [
        (racer, true, true, "rnr rrr 0:0 2 3 open"),
        (racer, true, false, "rn- rrr 0:0 2 3 gone"),
        (gloam, false, true, "rn- rrr 1:0 2 3 closed"),
        (gloam, false, false, "rn- rrr 0:0 2 3 open"),
    ] {
        let mut table = Table::new(if standing { C } else { R }, text, 0, [0; 2]);
        table = if standing { table.standing() } else { table };
        let gone = table.duel.sides[0].field[2].take().unwrap();
        table.duel.sides[0].deck.insert(0, gone);
        table.answers = answers;
        assert_eq!(table.play(Arrive(0)).shows(), wanted, "{answers} {text}");
    }
}

#[test]
fn cards_lie_beneath_a_stacker() {
    let plain = "<link target=\"msg:27591\">Stacker</link>";
    let under = |table: &Table| table.mine.map(|id| table.duel.things[id].under.len());
    // The chased one goes beneath it, and what lay there with it; all are discarded with the last.
    let mut table = Table::new(C, plain, 0, [0; 2]).play(Play);
    assert_eq!((table.shows().as_str(), under(&table)), ("rrr rrr 0:0 3 5 open", [0, 1, 0]));
    let second = table.duel.sides[0].hand[0];
    table.duel.things[second].known = table.duel.things[table.card].known.clone();
    table.act(0, Act::Play(second, 1));
    assert_eq!(table.duel.things[second].under.len(), 2);
    let gone = table.duel.sides[0].discard.len();
    table.duel.destroy(second);
    assert_eq!(table.duel.sides[0].discard.len(), gone + 3);
    // One or two cards beneath my middle creature.
    let bury = |mut table: Table, count: usize| {
        let deck = &mut table.duel.sides[0].deck;
        table.duel.things[table.mine[1]].under = deck.split_off(deck.len() - count);
        table
    };
    let troll = "When one of my allies is destroyed, you may put it face down beneath me. I get <b>+2 attack</b> for each card beneath me.";
    for (answers, power) in [(true, (6, 2)), (false, (4, 2))] {
        let mut table = bury(Table::new(C, troll, 0, [0; 2]).standing(), 1);
        table.answers = answers;
        table.duel.destroy(table.mine[0]);
        table.duel.go_on();
        table.answer();
        assert_eq!(table.duel.power(table.card), power);
    }
    let scout = Table::new(C, "I get <b>+2 defense</b> for each card beneath me.", 0, [0; 2]).standing();
    assert_eq!(bury(scout, 2).duel.power(0).1.max(0), 2, "another card has none");
    let mut barrier = bury(Table::new(R, "While I'm zapped, all your creatures get +2 defense for each card beneath them.", 0, [0; 2]), 2);
    barrier.duel.things[barrier.card].zapped = true;
    assert_eq!(barrier.mine.map(|id| barrier.duel.power(id).1), [2, 6, 2]);
    let crawler = "When I'm about to be destroyed, you may destroy a card beneath me instead.";
    let rows: &[(Kind, &str, usize, Move, &str, usize)] = &[
        (C, crawler, 1, Attack(-1), "rzr rrr 0:0 3 5 zapped", 0),
        (C, crawler, 0, Attack(-1), "r-r rrr 0:0 3 5 gone", 0),
        (R, "[Spend 1], Turn me face down >> Draw a card for each of your stacked cards.", 2, Use, "rrr rrr 0:0 5 4 closed", 2),
        (T, "Draw a card, plus two cards for each card beneath your battling creature.", 1, Attack(1), "rzr r-r 1:0 6 5 gone", 1),
        (T, "Zap an opponent's creature, plus an extra creature for each card beneath your battling creature.", 1, Attack(1), "rzr z-r 1:0 3 5 gone", 1),
        (T, "Zap an opponent's creature, plus an extra creature for each card beneath your battling creature.", 2, Attack(1), "rzr z-z 1:0 3 5 gone", 2),
    ];
    for (kind, text, count, what, wanted, left) in rows {
        let table = Table::new(*kind, text, 0, [0; 2]);
        let table = bury(if *kind == C { table.standing() } else { table }, *count);
        let table = table.play(*what);
        assert_eq!((table.shows().as_str(), under(&table)[1]), (*wanted, *left), "{text}");
    }
    // A Stacker in the middle: a card from the hand beneath it, or one from there for its foe.
    let stacker = |table: &mut Table| table.duel.things[table.mine[1]].known = Arc::new(card(98, C, [2; 3], [0; 4], plain));
    let mut bow = Table::new(R, "[Spend 0], Turn me face down >> Put a card from your hand beneath one of your Stacker creatures.", 0, [0; 2]);
    stacker(&mut bow);
    let bow = bow.play(Use);
    assert_eq!((bow.shows().as_str(), under(&bow)), ("rrr rrr 0:0 2 5 closed", [0, 1, 0]));
    let canyon = "[Spend 0], Turn me face down, destroy a card from beneath one of your Stackers >> Stun its foe.";
    let mut table = bury(Table::new(R, canyon, 0, [0; 2]), 1);
    assert!(table.duel.may(0, Act::Use(table.card, 0)).is_err());
    stacker(&mut table);
    let table = table.play(Use);
    assert_eq!((table.shows().as_str(), under(&table)), ("rrr rsr 0:0 3 5 closed", [0; 3]));
    let hungry = "[Y]: Put a creature or resource card from your hand face down beneath me.";
    let mut table = Table::new(C, hungry, 0, [0; 2]).standing();
    let top = table.duel.sides[0].deck.last().copied().unwrap();
    table.duel.things[top].known = Arc::new(card(97, C, [2; 3], [1, 0, 0, 0], ""));
    let table = table.play(Attack(1));
    assert_eq!((table.shows().as_str(), under(&table)), ("rzr r-r 1:0 2 5 zapped", [0, 1, 0]));
    // Three stars for each.
    let mut table = bury(Table::new(R, "[Stars 0], Turn me face down >> Your battling creature gets three extra stars for each card beneath it.", 0, [0; 2]), 2);
    table.act(0, Act::Attack(1));
    let before = table.duel.battle.as_ref().unwrap().stars[0];
    table.act(0, Act::Use(table.card, 0));
    assert_eq!(table.duel.battle.as_ref().unwrap().stars[0], before + 6);
}
