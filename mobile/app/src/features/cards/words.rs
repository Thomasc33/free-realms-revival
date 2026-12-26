//! What a card's text does. The game's own rule trees are not read; its texts are regular enough to
//! read those instead. A line is read whole or not at all, and a card with an unread line says so
//! (`Known::unread`), so nothing happens that the card does not say. The rarer sentences are in
//! [`super::phrases`].
use super::{instead, laws, phrases};
use fr_assets::tcg::{Card, Kind, Sphere};

/// What a text calls a card by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A kind of creature, by the game's number.
    Folk(i32),
    Sphere(Sphere),
    Hero,
    /// "When I chase a creature, it's not destroyed. It's turned face down and placed beneath me instead", says
    /// the game's help (27591).
    Stacker,
}

impl Sort {
    pub fn is(self, card: &Card) -> bool {
        match self {
            Self::Folk(sort) => card.sorts.contains(&sort),
            Self::Sphere(sphere) => card.sphere == Some(sphere),
            Self::Hero => card.hero,
            Self::Stacker => card.text.lines().any(|line| plain(line) == "Stacker"),
        }
    }
}

/// Swords, hats, tools: a kind of resource.
pub const ITEM: Sort = Sort::Folk(90039);

/// The game's numbers for the kinds that texts name. They were found from the cards that have them.
const SORTS: [(&str, Sort); 23] = [
    ("stacker", Sort::Stacker),
    ("feathered drake", Sort::Folk(90133)),
    ("manguana", Sort::Folk(90135)),
    ("pirate", Sort::Folk(90104)),
    ("item", ITEM),
    ("forest troll", Sort::Folk(90022)),
    ("blacksmith", Sort::Folk(90002)),
    ("robgoblin", Sort::Folk(90004)),
    ("chugawug", Sort::Folk(90006)),
    ("thugawug", Sort::Folk(90071)),
    ("animal", Sort::Folk(90008)),
    ("pixie", Sort::Folk(90009)),
    ("changeling", Sort::Folk(90018)),
    ("dwarf", Sort::Folk(90025)),
    ("plant", Sort::Folk(90032)),
    ("miner", Sort::Folk(90059)),
    ("yeti", Sort::Folk(90005)),
    ("ninja", Sort::Folk(90007)),
    ("[nature]", Sort::Sphere(Sphere::Nature)),
    ("[chaos]", Sort::Sphere(Sphere::Chaos)),
    ("[machine]", Sort::Sphere(Sphere::Machine)),
    ("[order]", Sort::Sphere(Sphere::Order)),
    ("hero", Sort::Hero),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Zapped,
    Stunned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// The card itself.
    Me,
    /// Who stands opposite the card.
    Foe,
    /// The one of that side in the battle.
    Fighter,
    /// The one that something happened to.
    That,
    One,
    All,
}

/// Which creatures are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    pub pick: Pick,
    /// Of the card's own side.
    pub mine: bool,
    /// Not the card itself.
    pub others: bool,
    pub sort: Option<Sort>,
    pub state: Option<State>,
    /// Only as the attacker, or only as the defender.
    pub attacking: Option<bool>,
    pub most_defense: Option<i32>,
    /// Only with a defense up to the card's own attack.
    pub weaker: bool,
    /// Not in the card's column, nor in that of the battle.
    pub elsewhere: bool,
    /// Not they, but who stands opposite them.
    pub opposite: bool,
    /// Of either side.
    pub anyone: bool,
    /// In the battle, or not in it.
    pub battling: Option<bool>,
    /// In a column beside the card's own, or beside that of whom it is about.
    pub next_to: bool,
    /// Nobody stands opposite.
    pub alone: bool,
    /// What they cost, from and to.
    pub cost: Option<(i32, i32)>,
    pub most_attack: Option<i32>,
    /// Only with an attack or a defense up to this.
    pub frail: Option<i32>,
    /// Only with less defense than who stands opposite has attack.
    pub outdone: bool,
    /// Not the one that this is about.
    pub besides: bool,
    /// Not stunned.
    pub awake: bool,
}

impl Who {
    pub const fn new(pick: Pick, mine: bool) -> Self {
        Self {
            pick,
            mine,
            others: false,
            sort: None,
            state: None,
            attacking: None,
            most_defense: None,
            weaker: false,
            elsewhere: false,
            opposite: false,
            anyone: false,
            battling: None,
            next_to: false,
            alone: false,
            cost: None,
            most_attack: None,
            frail: None,
            outdone: false,
            besides: false,
            awake: false,
        }
    }
}

pub const ME: Who = Who::new(Pick::Me, true);
pub const FOE: Who = Who::new(Pick::Foe, false);
pub const FIGHTER: Who = Who::new(Pick::Fighter, true);
pub const RIVAL: Who = Who::new(Pick::Fighter, false);

/// Whom the event that set the card off is about.
pub const THAT: Who = Who { anyone: true, ..Who::new(Pick::That, true) };

/// Cards that lie in a hand or a pile, by what is printed on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cards {
    pub kind: Option<Kind>,
    pub sort: Option<Sort>,
    /// From and to.
    pub cost: Option<(i32, i32)>,
    /// At least these gems, and so many of any.
    pub gems: [i32; 4],
    pub many: i32,
    /// But none of this kind.
    pub but: Option<Kind>,
}

impl Cards {
    pub fn holds(&self, card: &Card) -> bool {
        self.kind.is_none_or(|kind| card.kind == kind)
            && self.but != Some(card.kind)
            && self.sort.is_none_or(|sort| sort.is(card))
            && self.cost.is_none_or(|(from, to)| (from..=to).contains(&card.cost))
            && self.gems.iter().zip(card.gems).all(|(least, have)| *least <= have)
            && self.many <= card.gems.iter().sum()
    }
}

/// Where a creature that is played for free comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    Hand,
    Discard,
    /// The cards just flipped.
    Turned,
}

/// Where it may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Any,
    Empty,
    /// An empty one, but not where the card with the text stood.
    Other,
    /// Where the one stood that this is about.
    Same,
}

/// Creatures that are played for free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Free {
    pub out: Out,
    pub cards: Cards,
    pub space: Space,
    pub most: i32,
    /// Its side may as well not.
    pub may: bool,
    /// They are destroyed at the end of the turn.
    pub doomed: bool,
}

/// A number that a card has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trait {
    Attack,
    Defense,
    Gems,
    Cost,
}

/// Whose number that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// Of the card with the text.
    Mine,
    /// Of the one that this is about.
    Thats,
    /// Of the one that gets the bonus.
    Own,
}

/// What a bonus is counted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Per {
    Once,
    Resource(Option<Sort>),
    ZappedResource,
    /// The scored cards in the creature's column.
    Pile,
    /// The other side's scored cards in the creature's column.
    FoePile,
    Ally,
    Creatures(Who),
    /// The cards in my hand, or in the other side's.
    Hand(bool),
    /// The cards of a kind in my discard pile.
    Discarded(Kind),
    /// The tricks I play in the battle: all of them, or those after this card.
    Tricks { after: bool },
    /// The cards beneath the creature, beneath my creature in the battle, and beneath all of mine.
    Beneath,
    BeneathFighter,
    Stacked,
    /// How often my flips of the battle hold these gems.
    Flipped([i32; 4]),
    /// A number of another card, as it is now.
    Its(Whose, Trait),
}

/// When a bonus is another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Better {
    /// For one of this sort.
    Is(Sort),
    /// With one of my Heroes in play.
    HeroInPlay,
    /// With so many cards in the score pile of its column.
    Pile(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Buff { who: Who, attack: i32, defense: i32, per: Per, better: Option<(Better, i32, i32)>, turn: bool },
    Draw(i32),
    Discard(i32),
    Score(i32),
    Stun(Who),
    Ready(Who),
    Zap(Who),
    Destroy(Who),
    /// Back into its owner's hand.
    Return(Who),
    /// It cannot be destroyed in this battle.
    Shield(Who),
    /// More cards to flip in the battle, for my side and for the other.
    Flip(i32, i32),
    /// One of the other side's resources.
    TurnResource,
    TurnMe,
    /// The same, when the battle is over.
    TurnMeAfter,
    Hunt(Who),
    Attack(Who),
    FoeAttacks,
    Move(Who),
    /// This creature, into an empty space that the side of the job chooses.
    MoveTo(usize),
    /// From my discard pile into my hand; only with a cost from and to, if they are named.
    Fetch(Option<Kind>, Option<(i32, i32)>),
    /// Discard up to so many cards, and do this for each.
    Trade(i32, Box<Do>),
    /// Destroy cards the other side has scored.
    Rob(i32),
    Coins(i32),
    NobodyDies,
    NobodyScores,
    NoTricks,
    /// When my creature wins this battle.
    IfWins(Vec<Do>),
    /// When my creature in the battle is of this sort.
    IfFighter(Sort, Vec<Do>),
    /// When my creature is the attacker, or the defender.
    IfAttacking(bool, Vec<Do>),
    /// What the gems of a battle set off, as long as its creature still stands.
    PowerUp(Vec<Do>),
    /// It is told that they did.
    Shine,
    /// The card for a battle that was won in this column.
    Point(usize),
    /// When my creature wins this battle by so many or more.
    IfWinsBy(i32, Vec<Do>),
    /// For whoever wins this battle.
    Winner(Vec<Do>),
    /// When the battle is over, whoever won it.
    After(Vec<Do>),
    /// Nobody wins the battle, and nobody is destroyed.
    EndBattle,
    /// When such a one is there, else the other.
    If(Who, Vec<Do>, Vec<Do>),
    /// A yes or no: pay this, and then that happens.
    May(Vec<Cost>, Vec<Do>),
    /// To so many, one after the other; or to fewer.
    Several { most: i32, fewer: bool, does: Box<Do> },
    /// As often as there are of these.
    Each(Per, Box<Do>),
    /// Discard up to `most` cards, then this for each. `given`: how many were.
    Exchange { most: i32, given: i32, does: Box<Do> },
    Stars(i32),
    /// Each card in my inventory is worth one coin and one star more.
    Rich,
    /// A card the other side has scored in the column that this is about.
    RobHere,
    /// Who stands opposite them attacks.
    FoeOf(Who),
    /// They are zapped, and who stands opposite is destroyed.
    Strike(Who),
    /// More defense for them as long as the card stays zapped.
    Lend(Who, i32),
    /// A random card that lies face down in my inventory is turned up, if it is a resource of this sort.
    Reveal(Sort),
    /// The rest of a price, where something is to be chosen; what follows is about the card chosen last.
    Price(Vec<Cost>, Vec<Do>),
    /// One of them is chosen, and this is about it.
    Choose(Who, Vec<Do>),
    /// The same with one of my open resources.
    ChooseResource(Vec<Do>),
    /// The resource that this is about.
    TurnThat,
    /// When there are so many of these or more.
    IfMany(Per, i32, Vec<Do>),
    /// Outside of the flips of a battle: so many cards from my deck, which then are discarded.
    TurnUp(i32),
    /// Those of them that are such cards come into my hand.
    TakeTurned(Cards),
    /// When one of them is such a card; this is then about it.
    IfTurned(Cards, Vec<Do>),
    /// When my flips of the battle show so many gems or more.
    IfGems(i32, Vec<Do>),
    /// All my gems of the battle count as red ones.
    AllRed,
    /// One card more is flipped when they are in the battle.
    FlipFor(Who),
    /// In the column of the battle.
    ScoreHere(i32),
    /// When I have an empty space, and else.
    IfSpace(Vec<Do>, Vec<Do>),
    PlayFree(Free),
    /// This creature, into a space that is to be chosen.
    Enter(usize, Free),
    /// A random card that lies face down in my inventory.
    BreakClosed,
    /// One from my hand, beside the turn's own card.
    PlayResource,
    /// A scored card goes to another pile of its owner; `true`: only one of mine.
    Repile(bool),
    /// One from this pile: see `rules::pile`.
    PileFrom(usize),
    /// The scored card that this is about.
    RepileThat,
    /// The creature itself, into the pile of its column.
    ScoreIt(Who),
    /// The top card of my deck is seen; then it may be discarded.
    Weigh,
    /// So many are seen and put back in an order of my choice.
    Arrange(i32),
    /// The top card of either deck is only seen; then: of this side's.
    Peek,
    Seen(usize),
    /// So many of these from my hand go on top of my deck, or as many as I like.
    OnDeck(Cards, i32, bool),
    /// The card that this is about, from my hand.
    ThatOnDeck,
    /// A card of the other side's hand goes on top of its deck.
    Meddle,
    /// Two of one side change places: one of these and one of those.
    Swap(Who, Who),
    /// A rule for as long as the card is in play; from a trick, for the battle.
    Law(laws::Law),
    /// One of these gets ready, the others do not.
    ReadyOne(Vec<usize>),
    /// This happens, unless a card steps in; and the question whether it does, for this price.
    Befall(instead::Fate),
    Instead(instead::Fate, Vec<Cost>, Vec<Do>),
    /// The creature that this is about, from the discard pile to beneath this card.
    Tuck,
    /// One of these from my hand, beneath the creature that this is about, or beneath this card.
    Bury(Cards),
    /// Attack and defense change places.
    Reverse(Who),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cost {
    ZapMe,
    TurnMe,
    DestroyMe,
    Discard(i32),
    Coins(i32),
    Zap(Who),
    Destroy(Who),
    /// One of my resources.
    TurnResource,
    /// So many of these cards from my hand.
    Give(Cards, i32),
    /// One is only chosen.
    Name(Who),
    /// One of these in my hand is shown.
    Reveal(Cards),
    /// A card in the score pile of the card's column is destroyed.
    Unscore,
    /// One of my other resources is.
    BreakResource,
    /// A card beneath one of these is.
    Unstack(Who),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Happening {
    Played,
    Destroyed,
    Won,
    Attacks,
    Attacked,
    Hunts,
    Readied,
    /// A creature comes into a column.
    Arrives,
    /// Another takes its place.
    Chased,
    /// It takes the place of another, and this is about the other.
    Chases,
    Trick,
    /// This is about the scored card.
    Scored,
}

#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// These gems were flipped in its battle.
    Gems([i32; 4]),
    /// More gems than so many were.
    Many(i32),
    /// In the owner's set phase, for coins.
    Spend(i32, Vec<Cost>),
    /// In a battle, for stars.
    Stars(i32, Vec<Cost>),
    /// The trick is played.
    Trick,
    Event(Happening, Who),
    /// This is about to happen to one of these.
    Before(instead::Before, Who),
    /// As long as it is in play, and in this state if one is named.
    Always(Option<State>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ability {
    pub when: When,
    /// Scored cards that must lie in its column.
    pub collect: i32,
    /// Cards the other side must have scored there.
    pub plunder: i32,
    /// By how much its battle must be won.
    pub margin: i32,
    /// There must be one of each of these.
    pub only: Vec<Who>,
    pub does: Vec<Do>,
}

impl Ability {
    pub fn new(when: When, does: Vec<Do>) -> Self {
        Self { when, collect: 0, plunder: 0, margin: 0, only: Vec::new(), does }
    }
}

/// A card with its text read.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub card: Card,
    pub abilities: Vec<Ability>,
    /// One of these must be in the battle for the trick, if any are named.
    pub needs: Vec<Who>,
    /// One coin less with such an ally; more or fewer coins when it takes the place of such a one.
    pub cheaper: Option<Sort>,
    pub chases: Option<(Sort, i32)>,
    pub cannot_be_stunned: bool,
    /// "While I'm attacking, my foe uses its attack instead of its defense", says the game's help (22927).
    pub trickster: bool,
    /// Lines that do nothing here.
    pub unread: Vec<String>,
}

/// After "your attacking creature gets ..." what is said of "it" and "its foe" is said of that creature: a
/// defender's side gets none of it. The lines of a trick go on from each other.
fn only_for_it(does: &mut [Do], it: &mut Option<Who>) {
    let named = |who: &Who| *who == FIGHTER || *who == RIVAL;
    for one in does {
        let of_it = match one {
            Do::Buff { who, .. } => {
                if who.pick == Pick::Fighter && who.mine && *who != FIGHTER {
                    *it = Some(*who);
                }
                false
            }
            Do::IfWins(_) | Do::IfWinsBy(..) | Do::IfFighter(..) => true,
            Do::Stun(who) | Do::Destroy(who) | Do::Return(who) | Do::Shield(who) | Do::Ready(who) | Do::Zap(who) => named(who),
            _ => false,
        };
        if let Some(it) = it.filter(|_| of_it) {
            *one = Do::If(it, vec![one.clone()], Vec::new());
        }
    }
}

impl Known {
    pub fn new(card: Card) -> Self {
        let mut known = Self {
            abilities: Vec::new(),
            needs: Vec::new(),
            cheaper: None,
            chases: None,
            cannot_be_stunned: false,
            trickster: false,
            unread: Vec::new(),
            card,
        };
        let text = known.card.text.clone();
        for line in text.lines() {
            let line = plain(line);
            if !line.is_empty() && known.line(&line).is_none() {
                known.unread.push(line);
            }
        }
        let mut it = None;
        for ability in &mut known.abilities {
            if ability.when != When::Trick {
                it = None;
            }
            only_for_it(&mut ability.does, &mut it);
        }
        known
    }

    fn line(&mut self, line: &str) -> Option<()> {
        // A few texts have a space too many.
        let low = line.to_lowercase().replace(" :", ":").replace(" ,", ",");
        let low = low.trim().trim_end_matches('.');
        let shape = Shape::of(low);
        match shape.text.as_str() {
            "i can't be stunned" => {
                self.cannot_be_stunned = true;
                return Some(());
            }
            // It says of the card what `Sort::Stacker` finds.
            "@" if low == "stacker" => return Some(()),
            "trickster" => {
                self.trickster = true;
                return Some(());
            }
            "i cost # coin less to play if i have a @ ally" => {
                self.cheaper = shape.sorts.first().copied();
                return Some(());
            }
            "when i chase a @, i cost # coins less" => {
                self.chases = Some((*shape.sorts.first()?, *shape.numbers.first()?));
                return Some(());
            }
            _ => {}
        }
        if let Some(rest) = low.strip_prefix("you can't play me unless your ") {
            let rest = Shape::of(rest);
            let word = ["@ creature is ", "@ is ", "@ or @ creature is "].iter().find_map(|start| rest.text.strip_prefix(start))?;
            let attacking = match word {
                "battling" => None,
                "attacking" => Some(true),
                "defending" => Some(false),
                _ => return None,
            };
            self.needs = rest.sorts.iter().map(|sort| Who { sort: Some(*sort), attacking, ..FIGHTER }).collect();
            return Some(());
        }
        if low == "you get an extra star while i'm battling" {
            for happening in [Happening::Attacks, Happening::Attacked] {
                self.abilities.push(Ability::new(When::Event(happening, ME), vec![Do::Stars(1)]));
            }
            return Some(());
        }
        if let Some((count, then)) = low.strip_prefix("if you flip more than ").and_then(|rest| rest.split_once(" gems while i'm battling, ")) {
            let count = *Shape::of(count).numbers.first()?;
            self.abilities.push(Ability::new(When::Many(count), sentences(then, ME)?));
            return Some(());
        }
        // "Zap me >> While I'm zapped, ...": the price is all that the action does.
        if let Some((action_words, rule, end)) = laws::as_long_as_zapped(low) {
            let spent = action(action_words, "zap me")?;
            let rule = Ability::new(When::Always(Some(State::Zapped)), laws::sentence(rule)?);
            self.abilities.extend([Ability { does: Vec::new(), ..spent }, rule, phrases::event(end)?]);
            return Some(());
        }
        // A moment, and what holds all the time.
        if let Some((moment, rule)) = low.split_once(". i get ").filter(|_| low.starts_with("when ")) {
            let first = phrases::event(moment.strip_prefix("when ")?)?;
            self.abilities.extend([first, always(&format!("i get {rule}"))?]);
            return Some(());
        }
        // Two moments in one line.
        if let Some((first, second)) = low.split_once(". when ").filter(|_| low.starts_with("when ")) {
            let first = phrases::event(first.strip_prefix("when ")?)?;
            self.abilities.extend([first, phrases::event(second)?]);
            return Some(());
        }
        let after = |word: &str| -> Option<(i32, &str)> {
            let (count, rest) = low.strip_prefix(word)?.split_once(':')?;
            Some((count.trim().parse().ok()?, rest.trim()))
        };
        // "Crush" and "Plunder" only name what is said in full: the first by the line itself, the other
        // by the game's messages 27825 to 27827, "at least two cards in my foe's score pile".
        let (collect, plunder, low) = match (after("collect "), after("plunder ")) {
            (Some((count, rest)), _) => (count, 0, rest),
            (_, Some((count, rest))) => (0, count, rest),
            _ if low.starts_with("collect ") || low.starts_with("plunder ") => return None,
            _ => (0, 0, low.strip_prefix("crush - ").unwrap_or(low)),
        };
        let about_to = ["when ", "whenever "].iter().find_map(|when| low.strip_prefix(when)).filter(|rest| rest.contains("about to "));
        let ability = if let Some(rest) = about_to {
            instead::before(rest)?
        } else if let Some((costs, then)) = low.split_once(">>") {
            action(costs, then.trim())?
        } else if let Some((gems, then)) = gems(low) {
            Ability::new(When::Gems(gems), sentences(then, ME)?)
        } else if let Some(rest) = low.strip_prefix("when ").or_else(|| {
            // One says "if your creature wins a battle" for the same.
            low.strip_prefix("if ").filter(|rest| self.card.kind != Kind::Trick && rest.contains(" wins a battle"))
        }) {
            phrases::event(rest)?
        } else if self.card.kind == Kind::Trick {
            // The lines of a trick are one thing that happens.
            let does = sentences(low, FIGHTER)?;
            if let Some(first) = self.abilities.first_mut() {
                first.does.extend(does);
                return Some(());
            }
            Ability::new(When::Trick, does)
        } else if low.starts_with("if it wins") {
            // It goes on with what the line before did in the battle.
            let action = self.abilities.last_mut().filter(|one| matches!(one.when, When::Stars(..)))?;
            action.does.extend(sentences(low, FIGHTER)?);
            return Some(());
        } else {
            always(low)?
        };
        self.abilities.push(Ability { collect, plunder, ..ability });
        Some(())
    }
}

/// Without markup.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for letter in text.chars() {
        match letter {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => out.push(letter),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `[rg]: rest`.
fn gems(line: &str) -> Option<([i32; 4], &str)> {
    let (inside, rest) = line.strip_prefix('[')?.split_once("]:")?;
    Some((gem_row(inside)?, rest.trim()))
}

/// `rg`: how many of each.
pub fn gem_row(inside: &str) -> Option<[i32; 4]> {
    let mut gems = [0; 4];
    for letter in inside.chars() {
        gems[['y', 'r', 'g', 'b'].iter().position(|one| *one == letter)?] += 1;
    }
    Some(gems)
}

/// `[spend 2], zap me` and what follows the arrow.
fn action(costs: &str, then: &str) -> Option<Ability> {
    let (head, rest) = costs.trim().strip_prefix('[')?.split_once(']')?;
    let (word, count) = head.split_once(' ')?;
    let count: i32 = count.trim().parse().ok()?;
    let mut paid = Vec::new();
    let mut trade = 0;
    let mut first = Vec::new();
    for cost in rest.split(',').map(str::trim).filter(|cost| !cost.is_empty()) {
        if cost == "discard up to three cards" {
            trade = 3;
        } else if cost == "flip a card" {
            // Nothing is given for it: it is what happens first.
            first.push(Do::TurnUp(1));
        } else {
            paid.push(phrases::cost(cost)?);
        }
    }
    // What it does to itself follows from the rules: a zapped one can neither hunt nor attack.
    let then = then.replace(". i can't do this unless i'm ready", "");
    let mut only = Vec::new();
    let mut then = then.as_str();
    // Nothing happens without that Hero: he is the price.
    if let Some(rest) = then.strip_prefix("zap one of your heroes. then ") {
        then = rest.strip_suffix(". you can't do this unless you have a hero in play")?;
        paid.push(phrases::cost("zap one of your heroes")?);
    }
    for (words, attacking) in [("attacking", Some(true)), ("battling", None)] {
        if let Some(rest) = then.strip_suffix(words).and_then(|rest| rest.strip_suffix(". you can't do this unless i'm ")) {
            only.push(Who { attacking, battling: Some(true), ..ME });
            then = rest;
        }
    }
    let when = match word {
        "spend" => When::Spend(count, paid.clone()),
        "stars" => When::Stars(count, paid.clone()),
        _ => return None,
    };
    let does = match then.strip_suffix(" that many opponent's creatures").filter(|_| trade > 0) {
        Some("stun") => vec![Do::Trade(trade, Box::new(Do::Stun(Who::new(Pick::One, false))))],
        Some(_) => return None,
        None if trade > 0 => return None,
        None => {
            // "It" is whom the price has named.
            let it = if paid.iter().any(|cost| matches!(cost, Cost::Unstack(_))) { THAT } else { FIGHTER };
            [first, sentences(then, it)?].concat()
        }
    };
    Some(Ability { only, ..Ability::new(when, does) })
}

pub fn event(what: &str) -> Option<(Happening, Who)> {
    let shape = Shape::of(what);
    let text = shape.text.as_str();
    let simple = match text {
        "you play me" => (Happening::Played, ME),
        "i'm destroyed" => (Happening::Destroyed, ME),
        "i win a battle" => (Happening::Won, ME),
        "i win a battle as the attacker" => (Happening::Won, Who { attacking: Some(true), ..ME }),
        "i win a battle as the defender" => (Happening::Won, Who { attacking: Some(false), ..ME }),
        "i attack" => (Happening::Attacks, ME),
        "i'm attacked" => (Happening::Attacked, ME),
        "i hunt" => (Happening::Hunts, ME),
        "you ready me" => (Happening::Readied, ME),
        "you play a creature" => (Happening::Arrives, Who::new(Pick::One, true)),
        "you play a trick" => (Happening::Trick, Who::new(Pick::One, true)),
        "your opponent plays a creature" => (Happening::Arrives, Who::new(Pick::One, false)),
        "your opponent plays a trick" => (Happening::Trick, Who::new(Pick::One, false)),
        "you score a card" => (Happening::Scored, Who::new(Pick::One, true)),
        "you chase me" => (Happening::Chased, ME),
        "you chase a creature" => (Happening::Chased, Who::new(Pick::One, true)),
        "i chase a creature" => (Happening::Chases, ME),
        _ => {
            for (ending, happening) in [
                (" wins a battle", Happening::Won),
                (" wins", Happening::Won),
                (" is destroyed", Happening::Destroyed),
                (" attacks", Happening::Attacks),
                (" is attacked", Happening::Attacked),
                (" hunts", Happening::Hunts),
            ] {
                if let Some(subject) = text.strip_suffix(ending) {
                    return Some((happening, who(subject, &shape)?));
                }
            }
            // "Your opponent plays my foe", or "your [Chaos] creature's foe".
            let foe = text.strip_prefix("your opponent plays ")?;
            let found = match foe.strip_suffix("'s foe") {
                Some(mine) => Who { opposite: true, pick: Pick::One, ..who(mine, &shape)? },
                None => who(foe, &shape)?,
            };
            (Happening::Arrives, found)
        }
    };
    Some(simple)
}

/// A rule that holds while the card is in play.
fn always(line: &str) -> Option<Ability> {
    let (line, state) = [(" while i'm ready", State::Ready), (" while i'm zapped", State::Zapped)]
        .into_iter()
        .find_map(|(ending, state)| Some((line.strip_suffix(ending)?, Some(state))))
        .or_else(|| Some((line.strip_prefix("while i'm zapped, ")?, Some(State::Zapped))))
        .unwrap_or((line, None));
    let does = sentences(line, ME)?;
    // Only what holds all the time; "draw a card" by itself says no moment.
    let holds = |one: &Do| matches!(one, Do::Buff { turn: false, .. } | Do::Shield(_) | Do::Rich | Do::FlipFor(_) | Do::Law(_));
    does.iter().all(holds).then(|| Ability::new(When::Always(state), does))
}

/// Words with the numbers and the sorts taken out.
pub struct Shape {
    pub text: String,
    pub numbers: Vec<i32>,
    pub sorts: Vec<Sort>,
}

impl Shape {
    pub fn of(line: &str) -> Self {
        const NUMBERS: [(&str, i32); 5] = [("one coin", 1), ("two", 2), ("three", 3), ("four", 4), ("five", 5)];
        let mut line = line.replace("  ", " ");
        for (word, value) in NUMBERS {
            line = match word.strip_suffix(" coin") {
                Some(_) => line.replace(word, "1 coin"),
                None => line.split(' ').map(|one| if one == word { value.to_string() } else { one.into() }).collect::<Vec<_>>().join(" "),
            };
        }
        let mut shape = Self { text: String::new(), numbers: Vec::new(), sorts: Vec::new() };
        let mut rest = line.as_str();
        let mut fresh = true;
        while let Some(letter) = rest.chars().next() {
            if fresh && let Some((name, sort)) = SORTS.iter().find(|(name, _)| rest.starts_with(name)) {
                let after = &rest[name.len()..];
                let after = ["es", "s"].iter().find_map(|plural| after.strip_prefix(plural)).unwrap_or(after);
                if !after.starts_with(char::is_alphabetic) {
                    shape.sorts.push(*sort);
                    shape.text.push('@');
                    rest = after;
                    continue;
                }
            }
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if digits > 0 {
                shape.numbers.push(rest[..digits].parse().unwrap_or(0));
                shape.text.push('#');
                rest = &rest[digits..];
                continue;
            }
            fresh = !letter.is_alphabetic() && letter != '\'';
            shape.text.push(letter);
            rest = &rest[letter.len_utf8()..];
        }
        shape.text = shape.text.replace("an @", "a @");
        shape
    }
}

/// One or more sentences. `it` is whom a sentence without a subject means.
pub fn sentences(text: &str, it: Who) -> Option<Vec<Do>> {
    let text = text.trim().trim_end_matches('.').replace("you may play a ", "maybe play a ");
    let text = ["score ", "swap ", "put it face down beneath me", "move one of your scored cards ", "put that card in any "]
        .iter()
        .fold(text, |text, what| text.replace(&format!("you may {what}"), &format!("maybe {what}")));
    let text = &if text.contains(" and play it ") { text.replace("you may take ", "maybe take ") } else { text };
    // To take a card back is asked for in any case.
    let back = text.ends_with(" from your discard pile and put it in your hand");
    let text = &if back { text.replace("you may take ", "take ") } else { text.clone() };
    if let Some(does) = phrases::together(text, it) {
        return Some(does);
    }
    // A choice nobody would be asked about is not read.
    if text.is_empty() || text.contains("you may ") {
        return None;
    }
    let mut does = Vec::new();
    for sentence in text.split(". ") {
        // "Draw two cards, then discard a card".
        for part in sentence.split(", then ") {
            let part = part.trim();
            let part = part.strip_prefix("then ").unwrap_or(part);
            does.extend(sentence_of(part, it).or_else(|| phrases::sentence(part, it))?);
        }
    }
    Some(does)
}

pub fn sentence_of(text: &str, it: Who) -> Option<Vec<Do>> {
    let inner = |rest: &str| sentences(rest, it);
    if let Some(rest) = text.strip_prefix("if it wins the battle, ") {
        return Some(vec![Do::IfWins(inner(rest)?)]);
    }
    for (words, attacking) in [("if i'm attacking, ", true), ("if i'm defending, ", false)] {
        if let Some(rest) = text.strip_prefix(words) {
            return Some(vec![Do::IfAttacking(attacking, inner(rest)?)]);
        }
    }
    let shape = Shape::of(text);
    if let Some(rest) = shape.text.strip_prefix("if it's a @") {
        let sort = *shape.sorts.first()?;
        let (_, then) = text.split_once(", ")?;
        let does = match rest {
            rest if rest.starts_with(" and it wins the battle, ") || rest.starts_with(" creature and it wins the battle, ") => {
                vec![Do::IfWins(inner(then)?)]
            }
            rest if rest.starts_with(", ") || rest.starts_with(" creature, ") => inner(then)?,
            _ => return None,
        };
        return Some(vec![Do::IfFighter(sort, does)]);
    }
    if let Some(does) = buff(&shape, it) {
        return Some(vec![does]);
    }
    let number = |at: usize| shape.numbers.get(at).copied();
    let of = |rest: &str| who(rest, &shape);
    let shape_text = shape.text.as_str();
    Some(vec![match shape_text {
        "draw a card" | "draw an extra card" => Do::Draw(1),
        "draw # cards" => Do::Draw(number(0)?),
        "discard a card" => Do::Discard(1),
        "discard # cards" => Do::Discard(number(0)?),
        "score a card" | "score an extra card" => Do::Score(1),
        "score # extra cards" | "score # cards" => Do::Score(number(0)?),
        "gain a coin" => Do::Coins(1),
        "gain # coins" => Do::Coins(number(0)?),
        "turn an opponent's resource face down" => Do::TurnResource,
        "turn me face down" => Do::TurnMe,
        "at the end of the battle, turn me face down" => Do::TurnMeAfter,
        "destroy an opponent's scored card" => Do::Rob(1),
        "destroy # opponent's scored cards" => Do::Rob(number(0)?),
        "creatures can't be destroyed during the battle" => Do::NobodyDies,
        "cards can't be scored during the battle" => Do::NobodyScores,
        "no more tricks can be played during the battle" => Do::NoTricks,
        "flip an extra card in the battle" => Do::Flip(1, 0),
        "each player flips an extra card in the battle" => Do::Flip(1, 1),
        "flip an extra card for your attacking creature in the battle" => Do::IfAttacking(true, vec![Do::Flip(1, 0)]),
        "flip # extra cards for your attacking creature in the battle" => Do::IfAttacking(true, vec![Do::Flip(number(0)?, 0)]),
        "flip an extra card for your defending creature in the battle" => Do::IfAttacking(false, vec![Do::Flip(1, 0)]),
        "flip # extra cards for your defending creature in the battle" => Do::IfAttacking(false, vec![Do::Flip(number(0)?, 0)]),
        "destroy my foe if its defense is # or less" => Do::Destroy(Who { most_defense: number(0), ..FOE }),
        "my foe attacks" => Do::FoeAttacks,
        "take a resource from your discard pile and put it in your hand" => Do::Fetch(Some(Kind::Resource), None),
        "take a trick from your discard pile and put it in your hand" => Do::Fetch(Some(Kind::Trick), None),
        "take a creature from your discard pile and put it in your hand" => Do::Fetch(Some(Kind::Creature), None),
        "take a card from your discard pile and put it in your hand" => Do::Fetch(None, None),
        "put me in your hand" => Do::Return(ME),
        "stun its foe" if it == THAT => Do::Stun(Who { opposite: true, ..THAT }),
        "stun its foe" | "stun the opponent's battling creature" => Do::Stun(RIVAL),
        "destroy its foe" => Do::Destroy(RIVAL),
        "put that creature's foe in its owner's hand" => Do::Return(RIVAL),
        "its foe can't be destroyed during the battle" => Do::Shield(RIVAL),
        "i attack without zapping" | "i attack" => Do::Attack(ME),
        "i hunt without zapping" => Do::Hunt(ME),
        text => {
            let ending = |ending: &str| text.strip_suffix(ending);
            let start = |start: &str| text.strip_prefix(start);
            if let Some(rest) = start("stun ") {
                Do::Stun(of(rest)?)
            } else if let Some(rest) = start("ready ") {
                Do::Ready(of(rest)?)
            } else if text == "zap a creature" {
                Do::Zap(Who { anyone: true, ..Who::new(Pick::One, true) })
            } else if let Some(rest) = start("zap ") {
                Do::Zap(of(rest)?)
            } else if let Some(rest) = start("destroy ") {
                Do::Destroy(of(rest)?)
            } else if let Some(rest) = start("move ") {
                Do::Move(of(rest)?)
            } else if let Some(rest) = start("put ").and_then(|rest| {
                [" in its owner's hand", " in their owner's hands"].iter().find_map(|ending| rest.strip_suffix(ending))
            }) {
                Do::Return(of(rest)?)
            } else if let Some(rest) =
                ending(" can't be destroyed during the battle").or_else(|| ending(" can't be destroyed while i'm battling"))
            {
                Do::Shield(of(rest)?)
            } else if let Some(rest) = ending(" can't be destroyed") {
                Do::Shield(of(rest)?)
            } else if let Some(rest) = ending(" hunt without zapping").or_else(|| ending(" hunts without zapping")) {
                Do::Hunt(of(rest)?)
            } else if let Some(rest) = ending(" attacks without zapping") {
                Do::Attack(of(rest)?)
            } else {
                return None;
            }
        }
    }])
}

/// `your attacking creature gets +3 attack and +1 defense (or ..., if it's a @) until ...`.
fn buff(shape: &Shape, it: Who) -> Option<Do> {
    let mut text = shape.text.replace("(or +", "(or +").replace(", +# def", " and +# def");
    let turn = text.contains(" until the end of the turn");
    text = text.replace(" until the end of the turn", "");
    let mut per = Per::Once;
    let sort = shape.sorts.first().copied();
    const PERS: [(&str, Per); 8] = [
        (" for each resource you have in play", Per::Resource(None)),
        (" for each opponent's scored card in my column", Per::FoePile),
        (" for each card in my foe's score pile", Per::FoePile),
        (" for each card in my score pile", Per::Pile),
        (" for each of my allies", Per::Ally),
        (" for each card in its score pile", Per::Pile),
        (" for each card in its foe's score pile", Per::FoePile),
        (" for each of its allies", Per::Ally),
    ];
    for (words, what) in PERS {
        let first = format!("{}, ", words.trim_start());
        if let Some(rest) = text.strip_suffix(words) {
            (text, per) = (rest.to_owned(), what);
        } else if let Some(rest) = text.strip_prefix(&first) {
            (text, per) = (rest.to_owned(), what);
        }
    }
    if let Some(rest) = text.strip_prefix("for each @ resource you have in play, ") {
        (text, per) = (rest.to_owned(), Per::Resource(Some(sort?)));
    } else if let Some(rest) = text.strip_prefix("for each zapped resource you have in play, ") {
        (text, per) = (rest.to_owned(), Per::ZappedResource);
    }
    let mut numbers = shape.numbers.iter().copied();
    let mut amounts = |text: &str| -> Option<(i32, i32)> {
        match text.trim() {
            "+# attack" => Some((numbers.next()?, 0)),
            "+# defense" => Some((0, numbers.next()?)),
            "-# attack" => Some((-numbers.next()?, 0)),
            "-# defense" => Some((0, -numbers.next()?)),
            "+# attack and +# defense" => Some((numbers.next()?, numbers.next()?)),
            _ => None,
        }
    };
    let (main, other) = match text.split_once(" (or ") {
        Some((main, other)) => (main.to_owned(), Some(other.trim_end_matches(')').to_owned())),
        None => (text, None),
    };
    let (subject, amount) = match [" gets ", " get "].iter().find_map(|verb| main.split_once(verb)) {
        Some((subject, amount)) => (Some(subject), amount),
        None if main.starts_with('+') => (None, main.as_str()),
        None => return None,
    };
    let who = match subject {
        Some(subject) => who(subject, shape)?,
        // A bare "+3 attack" is the card's own power-up.
        None => it,
    };
    let (attack, defense) = amounts(amount)?;
    let better = match other {
        Some(other) => {
            let (amount, _) = [", if it's a @", " if it's a @"].iter().find_map(|words| other.split_once(words))?;
            let (attack, defense) = amounts(amount)?;
            Some((Better::Is(*shape.sorts.last()?), attack, defense))
        }
        None => None,
    };
    Some(Do::Buff { who, attack, defense, per, better, turn })
}

/// A noun phrase, in the words of [`Shape`].
pub fn who(text: &str, shape: &Shape) -> Option<Who> {
    match text {
        "me" | "i" => return Some(ME),
        "my foe" | "that foe" => return Some(FOE),
        "it" => return Some(FIGHTER),
        "that creature" => return Some(THAT),
        "that ally" => return Some(THAT),
        "the opponent's battling creature" | "the opposing battling creature" | "its foe" => return Some(RIVAL),
        _ => {}
    }
    for start in ["the foe of ", "the foes of "] {
        if let Some(rest) = text.strip_prefix(start) {
            return Some(Who { opposite: true, ..who(rest, shape)? });
        }
    }
    if let Some(found) = phrases::which(text, shape) {
        return Some(found);
    }
    let (text, elsewhere) = match text.strip_suffix(" in another column") {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let (text, weaker) = match text.strip_suffix(" with defense equal to or less than my attack") {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    if text == "one of my foe's allies" {
        return Some(Who { elsewhere: true, ..Who::new(Pick::One, false) });
    }
    let (text, most_defense) = [" with # defense or less", " with defense # or less"]
        .iter()
        .find_map(|ending| Some((text.strip_suffix(ending)?, Some(*shape.numbers.last()?))))
        .unwrap_or((text, None));
    const STARTS: [(&str, Pick, bool); 17] = [
        ("one of your opponent's ", Pick::One, false),
        ("all of your opponent's ", Pick::All, false),
        ("all of your ", Pick::All, true),
        ("all opponent's ", Pick::All, false),
        ("opponent's ", Pick::All, false),
        ("one of my ", Pick::One, true),
        ("one of your ", Pick::One, true),
        ("all my ", Pick::All, true),
        ("all your opponent's ", Pick::All, false),
        ("all your ", Pick::All, true),
        ("each of my ", Pick::All, true),
        ("each of your ", Pick::All, true),
        ("an opponent's ", Pick::One, false),
        ("the opponent's ", Pick::Fighter, false),
        ("my ", Pick::All, true),
        ("your ", Pick::Fighter, true),
        ("a ", Pick::One, true),
    ];
    let (rest, pick, mine) =
        STARTS.iter().find_map(|(start, pick, mine)| Some((text.strip_prefix(start)?, *pick, *mine)))?;
    let mut found = Who { most_defense, weaker, elsewhere, ..Who::new(pick, mine) };
    let words: Vec<&str> = rest.split(' ').collect();
    for (i, word) in words.iter().enumerate() {
        match *word {
            "ready" => found.state = Some(State::Ready),
            "zapped" => found.state = Some(State::Zapped),
            "stunned" => found.state = Some(State::Stunned),
            "attacking" => found.attacking = Some(true),
            "defending" => found.attacking = Some(false),
            "battling" => {}
            "other" => found.others = true,
            "@" => found.sort = Some(*shape.sorts.first()?),
            "creature" | "creatures" if i + 1 == words.len() => {}
            "ally" | "allies" if i + 1 == words.len() => found.others = true,
            _ => return None,
        }
    }
    // "My battling ally" is one, though "my allies" are all.
    if text.starts_with("my ") && ["battling", "attacking", "defending"].contains(&words[0]) {
        found.pick = Pick::Fighter;
    }
    // "Your Hero" outside of a battle would mean one in play; no text that is read says that.
    Some(found)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn card(id: i32, kind: Kind, [cost, attack, defense]: [i32; 3], gems: [i32; 4], text: &str) -> Known {
        Known::new(Card {
            id,
            title: format!("Card {id}"),
            text: text.into(),
            lore: String::new(),
            kind,
            sphere: Some(Sphere::Chaos),
            hero: false,
            cost,
            attack,
            defense,
            gems,
            sorts: vec![90008],
            set: 1,
            number: id,
        })
    }

    fn read(kind: Kind, text: &str) -> Vec<Ability> {
        let known = card(1, kind, [1, 1, 1], [0; 4], text);
        assert_eq!(known.unread, Vec::<String>::new());
        known.abilities
    }

    #[test]
    fn texts_become_what_they_say() {
        let buff = |who, attack, defense| Do::Buff { who, attack, defense, per: Per::Once, better: None, turn: false };
        let does = |kind, text: &str| read(kind, text).remove(0).does;
        let powers = read(Kind::Creature, "[RG]: <b>+3 attack, +1 defense</b>.\n[Y]: Ready one of my allies.");
        assert_eq!((&powers[0].when, &powers[0].does[..]), (&When::Gems([0, 1, 1, 0]), &[buff(ME, 3, 1)][..]));
        assert_eq!(powers[1].does, [Do::Ready(Who { others: true, ..Who::new(Pick::One, true) })]);
        let act = read(Kind::Resource, "[Stars 2], Zap me >> Your battling creature gets +1 attack and +2 defense. At the end of the battle, turn me face down.");
        assert_eq!(act[0].when, When::Stars(2, vec![Cost::ZapMe]));
        assert_eq!(act[0].does, [buff(FIGHTER, 1, 2), Do::TurnMeAfter]);
        let better = does(Kind::Trick, "Your attacking creature gets +2 attack (or +4 attack, if it's a [Chaos] creature).");
        let sort = Sort::Sphere(Sphere::Chaos);
        let who = Who { attacking: Some(true), ..FIGHTER };
        let wanted = Do::Buff { who, attack: 2, defense: 0, per: Per::Once, better: Some((Better::Is(sort), 4, 0)), turn: false };
        assert_eq!(better, [wanted]);
        assert_eq!(does(Kind::Creature, "When I win a battle, draw two cards, then discard a card."), [Do::Draw(2), Do::Discard(1)]);
        let animals = Who { others: true, sort: Some(Sort::Folk(90008)), ..Who::new(Pick::All, true) };
        assert_eq!(does(Kind::Creature, "All my Animal allies get +1 defense."), [buff(animals, 0, 1)]);
        let collect = read(Kind::Creature, "Collect 2: +1 attack.");
        assert_eq!((collect[0].collect, &collect[0].when), (2, &When::Always(None)));
        let known = card(1, Kind::Creature, [1; 3], [0; 4], "Dance\n[Y]: Draw a card. Win the game.");
        assert_eq!((known.unread.len(), known.abilities.len()), (2, 0), "read whole or not at all");
    }

    /// How many of the game's cards are understood, when `FREEREALMS_GAME` names them. The rest says so on the card.
    #[test]
    fn most_cards_in_the_opponents_decks_are_understood() {
        let Some(game) = std::env::var_os("FREEREALMS_GAME") else { return };
        let data = std::path::Path::new(&game).join("client/tcg/data");
        let read = |name: &str| std::fs::read(data.join(name)).unwrap();
        let cards = fr_assets::tcg::cards(&read("archetypes/storage.dat")).unwrap();
        let known: Vec<_> = cards.into_iter().filter(|card| !card.title.is_empty() && card.set > 0).map(Known::new).collect();
        let whole: std::collections::HashSet<i32> =
            known.iter().filter(|card| card.unread.is_empty()).map(|card| card.card.id).collect();
        let duels = fr_assets::tcg::opponents(&read("tutorial/index"), &read("tutorial/objects")).unwrap();
        let share = |numbers: &[i32]| {
            let played: Vec<i32> = duels.iter().filter(|(number, _)| numbers.contains(number)).flat_map(|(_, duel)| duel.deck.clone()).collect();
            played.iter().filter(|card| whole.contains(card)).count() as f32 / played.len() as f32
        };
        let menu = share(&super::super::CHALLENGES.map(|(_, number)| number));
        let all = share(&duels.keys().copied().collect::<Vec<_>>());
        println!("read whole: {} of all {} cards; {menu:.2} of the decks on the menu, {all:.2} of everybody's", whole.len(), known.len());
        if std::env::var_os("SHOW_UNREAD").is_some() {
            known.iter().flat_map(|card| &card.unread).for_each(|line| println!("  {line}"));
        }
        assert_eq!((whole.len(), known.len()), (617, 715));
    }
}
