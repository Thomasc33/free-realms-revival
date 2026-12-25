//! Reader of the card scripts (`tcg/data/archetypes`): three archives of zlib streams holding
//! cards (`index.dat`), actions (`actionIndex.dat`) and rules (`ruleIndex.dat`). An object starts
//! with its class id and version, once per class level. A rule is one expression tree.
//!
//! The layouts are those of the client's readers (`FreeRealmsTCG.dll`; class ids and addresses in
//! `notes/Research/TCG Player Matches.md`). Every object of the original archives reads to its
//! last byte this way; one that does not is an error, never a guess.
use crate::card_service::Reader;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Where a client keeps the scripts, below its own folder, and all there is of them.
pub const FOLDER: &str = "tcg/data/archetypes";
pub const FILES: [&str; 6] =
    ["index.dat", "storage.dat", "actionIndex.dat", "actionStorage.dat", "ruleIndex.dat", "ruleStorage.dat"];

/// The scripts of the host's own client, named once by the gateway's `--client-locale`.
static CLIENT: OnceLock<PathBuf> = OnceLock::new();

/// `locale` is the client's `locale` folder; the scripts are looked for beside it.
pub fn find_beside(locale: &Path) {
    let _ = CLIENT.set(beside(locale));
}

pub fn beside(locale: &Path) -> PathBuf {
    locale.with_file_name(FOLDER)
}

pub fn client_folder() -> Option<&'static Path> {
    CLIENT.get().map(PathBuf::as_path)
}

/// (R) Bounds well above the original files: an expanded object, a list, and nested objects.
const MAX_OBJECT: usize = 4 << 20;
const MAX_LIST: i32 = 10_000;
const MAX_DEPTH: u32 = 100;
const MAX_FILE: u64 = 64 << 20;

pub type Map = BTreeMap<i32, Value>;

/// `ValueData` (class 22).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Nothing,
    Bool(bool),
    Int(i32),
    Text(String),
    /// A line of the client's own message list.
    Message(i32),
    Node(Box<Node>),
    Ints(Vec<i32>),
    Texts(Vec<String>),
    List(Vec<Value>),
    IntMap(BTreeMap<i32, i32>),
    Map(Map),
}

/// One expression of a rule.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Settings every expression may carry.
    pub keys: Map,
    /// What a query asks of the things it looks at.
    pub filters: Map,
    pub left: Option<Box<Node>>,
    pub right: Option<Box<Node>>,
    pub op: Op,
}

impl Node {
    pub fn number(value: i32) -> Self {
        let op = Op::Value { prop: 0, node_prop: 0, area: 0, value: Value::Int(value), extra: [0; 2] };
        Self { keys: Map::new(), filters: Map::new(), left: None, right: None, op }
    }
}

/// An operation on [`Node::left`] and [`Node::right`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Math {
    And,
    Or,
    Lt,
    Gt,
    Eq,
    Ge,
    Le,
    Ne,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Min,
    Max,
    Neg,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Math(Math),
    DivRound { up: bool },
    Repeat,
    While,
    IfThen { condition: Option<Box<Node>> },
    Each { target: i32, area: i32 },
    Sum { area: i32, key: i32 },
    Pile { pile: i32, compare: i32, value: Value },
    Target { pile: i32, not: bool, message: Option<i32>, key: i32, other: Option<Value> },
    LastAction { event: i32, by: i32 },
    Macro { id: i32 },
    Value { prop: i32, node_prop: i32, area: i32, value: Value, extra: [i32; 2] },
    Action { target: i32, event: i32, phase: i32, force: bool, prop: i32 },
    Play { area: i32, message: Option<i32>, default: bool, no_effect: bool },
    Emit { message: Option<i32>, class: i32 },
    Move { to: i32, from: i32, position: i32, node_prop: i32, emit: i32 },
    SetEnvironment { area: i32, text: String, extra: [i32; 2] },
    HasProp { extra: [i32; 2] },
}

/// Rule ids by the list they stand in. (R) The lists' meaning is not settled: the client's readers
/// number them 2, 3 and 4.
pub type RuleLists = [Vec<i32>; 3];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub id: i32,
    pub defining: i32,
    pub props: Map,
    pub lists: RuleLists,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Action {
    pub id: i32,
    pub name: Option<i32>,
    pub message: Value,
    pub lists: RuleLists,
    pub props: Map,
}

/// All scripts of one client.
#[derive(Clone, Debug, Default)]
pub struct Scripts {
    pub cards: BTreeMap<i32, Card>,
    pub actions: BTreeMap<i32, Action>,
    pub rules: BTreeMap<i32, Option<Node>>,
}

impl Scripts {
    /// `folder` is a client's [`FOLDER`].
    pub fn load(folder: &Path) -> io::Result<Self> {
        let [cards, card_data, actions, action_data, rules, rule_data] = FILES;
        Ok(Self {
            cards: archive(folder, cards, card_data, |script| script.card())?,
            actions: archive(folder, actions, action_data, |script| script.action())?,
            rules: archive(folder, rules, rule_data, |script| script.rule())?,
        })
    }
}

fn bad(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("card script: {what}"))
}

/// The index: two numbers of its own, then id, packed size, size and offset of each object.
fn archive<T>(
    folder: &Path,
    index: &str,
    storage: &str,
    read: fn(&mut Script) -> io::Result<T>,
) -> io::Result<BTreeMap<i32, T>> {
    let file = |name: &str| {
        let path = folder.join(name);
        let named = |error: io::Error| io::Error::new(error.kind(), format!("{}: {error}", path.display()));
        if std::fs::metadata(&path).map_err(named)?.len() > MAX_FILE {
            return Err(bad(format!("{name} is too large")));
        }
        std::fs::read(&path).map_err(named)
    };
    let (index_bytes, storage_bytes) = (file(index)?, file(storage)?);
    let mut rows = Reader::new(&index_bytes);
    rows.int()?;
    rows.int()?;
    let mut all = BTreeMap::new();
    while !rows.finished() {
        let id = rows.int()?;
        let [packed, size, offset] = [rows.int()?, rows.int()?, rows.int()?].map(usize::try_from);
        let (Ok(packed), Ok(size), Ok(offset)) = (packed, size, offset) else {
            return Err(bad(format!("{index} row {id} is damaged")));
        };
        let object = offset
            .checked_add(packed)
            .and_then(|end| storage_bytes.get(offset..end))
            .filter(|_| size <= MAX_OBJECT)
            .ok_or_else(|| bad(format!("{storage} lacks object {id}")))?;
        let object = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(object, size)
            .map_err(|_| bad(format!("{storage} object {id} does not unpack")))?;
        let mut script = Script { from: Reader::new(&object), depth: 0 };
        let read = read(&mut script).map_err(|error| bad(format!("{storage} object {id}: {error}")))?;
        if !script.from.finished() {
            return Err(bad(format!("{storage} object {id} has bytes left over")));
        }
        all.insert(id, read);
    }
    Ok(all)
}

const VALUE: i32 = 22;
const PROPERTY_SET: i32 = 23;
const MESSAGE: i32 = 337;
const RULE: i32 = 5;
const ACTION: i32 = 18;
const FORMAT: i32 = 19;
const CARD: i32 = 90_020;

struct Script<'a> {
    from: Reader<'a>,
    depth: u32,
}

impl Script<'_> {
    fn int(&mut self) -> io::Result<i32> {
        self.from.int()
    }

    fn flag(&mut self) -> io::Result<bool> {
        match self.int()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(bad(format!("{other} is no yes or no"))),
        }
    }

    fn class(&mut self, id: i32) -> io::Result<()> {
        let found = self.int()?;
        self.int()?;
        if found == id { Ok(()) } else { Err(bad(format!("class {found} instead of {id}"))) }
    }

    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> io::Result<T>) -> io::Result<Vec<T>> {
        let count = self.int()?;
        if !(0..=MAX_LIST).contains(&count) {
            return Err(bad(format!("a list of {count}")));
        }
        (0..count).map(|_| one(self)).collect()
    }

    fn ints(&mut self) -> io::Result<Vec<i32>> {
        self.list(Self::int)
    }

    fn map(&mut self) -> io::Result<Map> {
        Ok(self.list(|script| Ok((script.int()?, script.value()?)))?.into_iter().collect())
    }

    fn lists(&mut self) -> io::Result<RuleLists> {
        Ok([self.ints()?, self.ints()?, self.ints()?])
    }

    /// An object that may be absent: the client writes 1 for "none".
    fn maybe<T>(&mut self, one: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<Option<T>> {
        if self.flag()? { Ok(None) } else { one(self).map(Some) }
    }

    fn message(&mut self) -> io::Result<i32> {
        self.class(MESSAGE)?;
        self.int()
    }

    fn absent(&mut self, what: &str) -> io::Result<()> {
        if self.flag()? { Ok(()) } else { Err(bad(format!("{what} is not supported"))) }
    }

    fn deeper<T>(&mut self, one: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        if self.depth >= MAX_DEPTH {
            return Err(bad("nested too deep"));
        }
        self.depth += 1;
        let read = one(self);
        self.depth -= 1;
        read
    }

    fn value(&mut self) -> io::Result<Value> {
        self.deeper(|script| {
            script.class(VALUE)?;
            let kind = script.int()?;
            // Whether the client owns the object; of no use here.
            script.int()?;
            Ok(match kind {
                0 => Value::Nothing,
                1 => Value::Bool(script.int()? != 0),
                2 => Value::Int(script.int()?),
                3 => Value::Text(script.from.string()?),
                10 => script.maybe(Self::message)?.map_or(Value::Nothing, Value::Message),
                5 => script.maybe(Self::node)?.map_or(Value::Nothing, |node| Value::Node(Box::new(node))),
                6 => Value::Ints(script.ints()?),
                7 => Value::Texts(script.list(|script| script.from.string())?),
                8 => Value::List(script.list(Self::value)?),
                13 => {
                    Value::IntMap(script.list(|script| Ok((script.int()?, script.int()?)))?.into_iter().collect())
                }
                14 => Value::Map(script.map()?),
                other => return Err(bad(format!("value type {other}"))),
            })
        })
    }

    fn child(&mut self) -> io::Result<Option<Box<Node>>> {
        self.maybe(|script| script.node().map(Box::new))
    }

    /// The header of every class level comes first; then the fields, from the innermost class out.
    fn node(&mut self) -> io::Result<Node> {
        self.deeper(Self::node_fields)
    }

    fn node_fields(&mut self) -> io::Result<Node> {
        let class = self.int()?;
        self.int()?;
        let (shape, extra_levels) = shape(class).ok_or_else(|| bad(format!("expression {class}")))?;
        // "Each" alone writes its own two numbers before what it is based on.
        let base_levels = if matches!(shape.0, Kind::Each) { 3 } else { 0 };
        for _ in base_levels..extra_levels {
            self.class(class)?;
        }
        let each = if base_levels > 0 { [self.int()?, self.int()?] } else { [0; 2] };
        for _ in 0..base_levels {
            self.class(class)?;
        }
        let mut node = Node {
            keys: self.map()?,
            filters: Map::new(),
            left: None,
            right: None,
            op: Op::Math(Math::And),
        };
        if matches!(shape.1, Base::Query | Base::Expression) {
            node.filters = self.map()?;
        }
        if shape.1 == Base::Expression {
            node.left = self.child()?;
            node.right = self.child()?;
        }
        node.op = match shape.0 {
            Kind::Math(math) => Op::Math(math),
            Kind::DivRound => Op::DivRound { up: self.flag()? },
            Kind::Repeat => Op::Repeat,
            Kind::While => Op::While,
            Kind::IfThen => Op::IfThen { condition: self.child()? },
            Kind::Each => Op::Each { target: each[0], area: each[1] },
            Kind::Sum => Op::Sum { area: self.int()?, key: self.int()? },
            Kind::Pile => Op::Pile { pile: self.int()?, compare: self.int()?, value: self.value()? },
            Kind::Target => {
                let (pile, not) = (self.int()?, self.flag()?);
                let message = self.maybe(Self::message)?;
                self.absent("a second target text")?;
                Op::Target { pile, not, message, key: self.int()?, other: self.maybe(Self::value)? }
            }
            Kind::LastAction => Op::LastAction { event: self.int()?, by: self.int()? },
            Kind::Macro => Op::Macro { id: self.int()? },
            Kind::Value => Op::Value {
                prop: self.int()?,
                node_prop: self.int()?,
                area: self.int()?,
                value: self.value()?,
                extra: [self.int()?, self.int()?],
            },
            Kind::Action => {
                let (target, event, phase) = (self.int()?, self.int()?, self.int()?);
                self.absent("an action inside an action")?;
                self.absent("a prevention text")?;
                Op::Action { target, event, phase, force: self.flag()?, prop: self.int()? }
            }
            Kind::Play => Op::Play {
                area: self.int()?,
                message: self.maybe(Self::message)?,
                default: self.flag()?,
                no_effect: self.flag()?,
            },
            Kind::Emit => Op::Emit { message: self.maybe(Self::message)?, class: self.int()? },
            Kind::Move => Op::Move {
                to: self.int()?,
                from: self.int()?,
                position: self.int()?,
                node_prop: self.int()?,
                emit: self.int()?,
            },
            Kind::SetEnvironment => Op::SetEnvironment {
                area: self.int()?,
                text: self.from.string()?,
                extra: [self.int()?, self.int()?],
            },
            Kind::HasProp => Op::HasProp { extra: [self.int()?, self.int()?] },
        };
        Ok(node)
    }

    fn rule(&mut self) -> io::Result<Option<Node>> {
        self.class(RULE)?;
        self.int()?;
        self.maybe(Self::node)
    }

    fn action(&mut self) -> io::Result<Action> {
        self.class(ACTION)?;
        Ok(Action {
            id: self.int()?,
            name: self.maybe(Self::message)?,
            message: self.value()?,
            lists: self.lists()?,
            props: self.map()?,
        })
    }

    fn card(&mut self) -> io::Result<Card> {
        self.class(CARD)?;
        self.class(CARD)?;
        let mut card = Card { id: self.int()?, defining: self.int()?, ..Card::default() };
        // How the card is drawn.
        self.int()?;
        if let Some((props, lists)) = self.maybe(Self::format)? {
            (card.props, card.lists) = (props, lists);
        }
        // Without foil, only with foil.
        self.int()?;
        self.int()?;
        Ok(card)
    }

    fn format(&mut self) -> io::Result<(Map, RuleLists)> {
        self.class(FORMAT)?;
        self.class(PROPERTY_SET)?;
        let read = (self.map()?, self.lists()?);
        // Hints for the client's computer player.
        self.list(|script| Ok((script.int()?, script.int()?)))?;
        Ok(read)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    Node,
    Query,
    Expression,
}

#[derive(Clone, Copy)]
enum Kind {
    Math(Math),
    DivRound,
    Repeat,
    While,
    IfThen,
    Each,
    Sum,
    Pile,
    Target,
    LastAction,
    Macro,
    Value,
    Action,
    Play,
    Emit,
    Move,
    SetEnvironment,
    HasProp,
}

/// What a class id is, and how many headers follow its first: one per class below it.
fn shape(class: i32) -> Option<((Kind, Base), usize)> {
    use Base::{Expression, Node, Query};
    let of = |kind, base, own: usize| {
        let below = match base {
            Node => 0,
            Query => 1,
            Expression => 2,
        };
        Some(((kind, base), own + below))
    };
    let math = |math| of(Kind::Math(math), Expression, 0);
    match class {
        26 => math(Math::And),
        27 => math(Math::Or),
        29 => math(Math::Lt),
        30 => math(Math::Gt),
        31 => math(Math::Eq),
        32 => math(Math::Ge),
        33 => math(Math::Le),
        34 => math(Math::Ne),
        36 => math(Math::Add),
        37 => math(Math::Sub),
        38 => math(Math::Mul),
        50 => math(Math::Neg),
        127 => math(Math::Min),
        145 => math(Math::Max),
        274 => math(Math::Div),
        381 => math(Math::Mod),
        28 => of(Kind::IfThen, Expression, 1),
        349 => of(Kind::DivRound, Expression, 1),
        367 => of(Kind::Repeat, Expression, 1),
        380 => of(Kind::While, Expression, 1),
        433 => of(Kind::HasProp, Expression, 1),
        35 => of(Kind::Each, Expression, 1),
        90_017 => of(Kind::Each, Expression, 2),
        368 => of(Kind::Sum, Expression, 1),
        90_018 => of(Kind::Sum, Expression, 2),
        76 => of(Kind::Pile, Query, 1),
        90_016 => of(Kind::Pile, Query, 2),
        75 => of(Kind::Target, Query, 1),
        90_021 => of(Kind::Target, Query, 2),
        47 => of(Kind::LastAction, Query, 1),
        90_019 => of(Kind::LastAction, Query, 2),
        366 => of(Kind::Macro, Node, 1),
        90_012 => of(Kind::Macro, Node, 2),
        40 => of(Kind::Value, Node, 1),
        90_026 => of(Kind::Value, Node, 2),
        44 => of(Kind::Action, Node, 1),
        90_013 => of(Kind::Action, Node, 2),
        49 => of(Kind::Play, Node, 1),
        90_022 => of(Kind::Play, Node, 2),
        48 => of(Kind::Emit, Node, 1),
        115 => of(Kind::Move, Node, 1),
        74 => of(Kind::SetEnvironment, Node, 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_service::put_int;

    /// Set `FREEREALMS_CARD_SCRIPTS` to a client's `tcg/data/archetypes` to read the original.
    #[test]
    fn card_scripts_of_a_client_read_to_the_last_byte() {
        let Some(folder) = std::env::var_os("FREEREALMS_CARD_SCRIPTS") else {
            return;
        };
        let scripts = Scripts::load(Path::new(&folder)).unwrap();
        assert_eq!(
            (scripts.cards.len(), scripts.actions.len(), scripts.rules.len()),
            (1_391, 2_948, 10_332)
        );
    }

    #[test]
    fn a_damaged_card_script_is_an_error_not_a_crash() {
        // A rule: "and" of nothing and an endless nest of itself.
        let mut bytes = Vec::new();
        for number in [RULE, 2, 7, 0] {
            put_int(&mut bytes, number);
        }
        for _ in 0..5_000 {
            for number in [26, 1, 26, 1, 26, 1, 0, 0, 0] {
                put_int(&mut bytes, number);
            }
        }
        let read = |bytes: &[u8]| Script { from: Reader::new(bytes), depth: 0 }.rule();
        assert!(read(&bytes).unwrap_err().to_string().contains("deep"));
        for end in 0..200 {
            assert!(read(&bytes[..end]).is_err());
        }
        let mut list = Vec::new();
        for number in [RULE, 2, 7, 0, 26, 1, 26, 1, 26, 1, i32::MAX] {
            put_int(&mut list, number);
        }
        assert!(read(&list).is_err());
    }
}
