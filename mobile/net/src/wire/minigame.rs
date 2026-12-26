//! What every minigame and battle shares: the offer with its goals and prizes (39/16, for a battle
//! 41/114), the start, the goals' progress (45/x), the result and the prize wheel, and the text
//! messages of the games that were movies (39/14). The windows are `features/movie/lifecycle.rs`.
//!
//! A run is known by the first number of its messages' header, `key` here: the run's instance, and
//! for a battle its encounter. The layouts are the server's `minigame.rs` and `encounter/card.rs`.
use super::{Op, Reader, Writer};

/// Everything of families 39 (runs) and 45 (goals).
pub const RUNS: Op = Op::Family(39);
pub const GOALS: Op = Op::Family(45);
/// The game a movie was to be opened for.
pub const MOVIE: Op = Op::Kind(26, 12);
pub const BATTLE_CARD: Op = Op::Kind(41, 114);
pub const BATTLE_READY: Op = Op::Kind(41, 107);
pub const BATTLE_STARTED: Op = Op::Kind(41, 2);
pub const BATTLE_ENDED: Op = Op::Kind(41, 121);

/// `MiniGameData.txt` types with a part of their own in the app, as the client's Lua names them.
pub mod kind {
    /// Tasks of people in the open world; the server offers those of both types as the second.
    pub const TASK: i32 = 1;
    pub const CHALLENGE: i32 = 2;
    pub const COMBAT: i32 = 4;
    pub const CHESS: i32 = 6;
    pub const CHECKERS: i32 = 7;
    pub const MATCH_THREE: i32 = 8;
    pub const MIMIC: i32 = 9;
    pub const RACING: i32 = 10;
    pub const DERBY: i32 = 11;
    pub const SOCCER: i32 = 12;
    pub const SHIPS: i32 = 13;
    pub const TOWER_DEFENSE: i32 = 14;
    pub const CARD_GAME: i32 = 16;
    pub const FISHING: i32 = 21;
    pub const WHEEL: i32 = 22;
    pub const TREASURE_WAR: i32 = 23;
    pub const SPOT: i32 = 1009;
}

/// (R) The server writes at most 64 goals and 32 prizes.
const MOST: u32 = 256;
/// The longest message of a movie the server writes or reads.
const MAX_TEXT: usize = 64 * 1024;

/// An item of a reward or a prize wheel; `name` and `icon` are ids for `text` and `Icon::Set`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prize {
    pub item: i32,
    pub name: i32,
    pub icon: i32,
    pub count: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bundle {
    pub coins: i32,
    pub stars: i32,
    pub items: Vec<Prize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Goal {
    pub id: u32,
    pub name: i32,
    pub description: i32,
    /// 1 Primary, 2 Secondary, 3 Job, 4 Bonus, 5 Elite.
    pub category: u32,
    /// Above 1 there is something to count.
    pub total: u32,
    pub coins: i32,
    pub stars: i32,
    /// Something that must not happen.
    pub avoid: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub key: i32,
    /// The instance a battle's requests name; `None` for a run of family 39.
    pub battle: Option<i32>,
    /// A row of `MiniGameData.txt`; 0 for a battle.
    pub game: i32,
    pub name: i32,
    pub icon: i32,
    pub description: i32,
    pub difficulty: i32,
    /// See [`kind`].
    pub kind: i32,
    pub goals: Vec<Goal>,
    /// What a win pays, as far as the server says it beforehand.
    pub reward: Bundle,
    /// The prize wheel.
    pub prizes: Bundle,
    /// It starts without a window: a lobby was before it.
    pub hidden: bool,
    /// It starts by itself, without a Go.
    pub micro: bool,
    /// It ends with a result window.
    pub results: bool,
    /// Only a battle: it runs already and this tells its goals again.
    pub running: bool,
}

/// What happened to a run. The `i32` is its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Offer(Offer),
    /// The reward and the wheel again, with what was won in between (39/68).
    Rewards(i32, Bundle, Bundle),
    /// 41/107: the start may be asked for now.
    Ready,
    Started(i32),
    /// Open this movie; the server waits for what the movie says first.
    Movie(String),
    /// A line for the movie: a name and its values, apart by tabs.
    Say(i32, String),
    GoalOpened { id: u32, total: u32 },
    GoalCounted { id: u32, count: u32 },
    GoalMet(u32),
    GoalFailed(u32),
    Over { key: i32, won: bool, stars: i32, seconds: i32, score: i32 },
    /// The rows of the result, by their name in `CodeStringMappings.txt`.
    Scores(i32, Vec<Score>),
    /// Where the wheel stops; coins without an item is its coin slot.
    Wheel(i32, Bundle),
    /// The run is gone from the server's side. Show the result, when there was one.
    Removed(i32),
    /// The battle is gone, without a result.
    BattleEnded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Score {
    pub name: String,
    /// 0 a count, 1 `count` out of `most`, 2 seconds, 4 the total.
    pub kind: i32,
    pub count: i32,
    pub most: i32,
    pub points: i32,
}

/// Read any of the messages above; `None` for others and for broken ones.
pub fn news(message: &[u8]) -> Option<News> {
    let mut r = Reader(message);
    let (family, kind) = (r.u16()?, *message.get(2)?);
    match family {
        39 => run(kind, message),
        41 => battle(message),
        45 => {
            r.skip(1)?;
            let id = r.u32()?;
            Some(match kind {
                1 => News::GoalOpened { id, total: r.u32()? },
                2 => News::GoalCounted { id, count: r.u32()? },
                3 => News::GoalMet(id),
                4 => News::GoalFailed(id),
                _ => return None,
            })
        }
        26 if MOVIE.matches(message) => {
            r.skip(2)?;
            r.word()?;
            Some(News::Movie(r.word()?))
        }
        _ => None,
    }
}

fn run(kind: u8, message: &[u8]) -> Option<News> {
    let mut r = Reader(message);
    r.skip(3)?;
    let key = r.i32()?;
    r.skip(4)?;
    let game = r.i32()?;
    Some(match kind {
        14 => {
            let size = r.u32()? as usize;
            let text = r.take(size).filter(|_| size <= MAX_TEXT)?;
            News::Say(key, std::str::from_utf8(text.strip_suffix(&[0])?).ok()?.into())
        }
        16 => News::Offer(info(&mut r, key, game)?),
        17 => News::Started(key),
        18 => {
            let won = byte(&mut r)? != 0;
            News::Over { key, won, stars: r.i32()?, seconds: r.i32()?, score: r.i32()? }
        }
        19 => News::Removed(key),
        45 => News::Wheel(key, bundle(&mut r)?),
        47 => {
            let count = r.u32().filter(|count| *count <= MOST)?;
            let row = |_| {
                let name = r.word()?;
                r.skip(4)?;
                let [kind, count, most, points] = words(&mut r)?;
                Some(Score { name, kind, count, most, points })
            };
            News::Scores(key, (0..count).map(row).collect::<Option<_>>()?)
        }
        68 => {
            let offer = info(&mut r, key, game)?;
            News::Rewards(key, offer.reward, offer.prizes)
        }
        _ => return None,
    })
}

fn battle(message: &[u8]) -> Option<News> {
    if BATTLE_READY.matches(message) {
        return Some(News::Ready);
    }
    if BATTLE_ENDED.matches(message) {
        return Some(News::BattleEnded);
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let (key, instance) = (r.i32()?, r.i32()?);
    if BATTLE_STARTED.matches(message) {
        return Some(News::Started(key));
    }
    if !BATTLE_CARD.matches(message) {
        return None;
    }
    // Six words, three flags and two words of the encounter come before the common record.
    r.skip(24 + 3 + 8)?;
    let mut offer = info(&mut r, key, 0)?;
    r.skip(2)?;
    offer.running = byte(&mut r)? != 0;
    (offer.battle, offer.hidden) = (Some(instance), false);
    Some(News::Offer(offer))
}

/// The record that 39/16, 39/68 and 41/114 have in common (`info_body`).
fn info(r: &mut Reader, key: i32, game: i32) -> Option<Offer> {
    let [name, icon, description, difficulty, _, kind] = words(r)?;
    r.skip(1)?;
    let (reward, _, prizes) = (bundle(r)?, bundle(r)?, bundle(r)?);
    let count = r.u32().filter(|count| *count <= MOST)?;
    let goals = (0..count).map(|_| goal(r)).collect::<Option<_>>()?;
    let flags = r.take(5)?;
    let (micro, results) = (flags[3] == 0, flags[4] != 0);
    r.word()?;
    r.skip(4 + 1 + 4 + 3)?;
    let hidden = byte(r)? != 0;
    r.skip(4)?;
    Some(Offer {
        key,
        battle: None,
        game,
        name,
        icon,
        description,
        difficulty,
        kind,
        goals,
        reward,
        prizes,
        hidden,
        micro,
        results,
        running: false,
    })
}

fn byte(r: &mut Reader) -> Option<u8> {
    r.take(1).map(|one| one[0])
}

fn words<const N: usize>(r: &mut Reader) -> Option<[i32; N]> {
    let mut out = [0; N];
    for word in &mut out {
        *word = r.i32()?;
    }
    Some(out)
}

/// `Goal::encode`.
fn goal(r: &mut Reader) -> Option<Goal> {
    let [id, name, description] = words(r)?;
    r.skip(1)?;
    let pays = bundle(r)?;
    r.skip(8)?;
    let (total, avoid) = (r.u32()?, r.u32()? != 0);
    r.skip(1)?;
    let (id, category) = (id as u32, r.u32()?);
    Some(Goal { id, name, description, category, total, coins: pays.coins, stars: pays.stars, avoid })
}

/// `minigame::reward_bundle`. Only items have been seen in it here; another kind of entry has a
/// length that is not known, so the whole message is refused.
fn bundle(r: &mut Reader) -> Option<Bundle> {
    const ITEM: i32 = 1;
    let trailing = byte(r)? != 0;
    let [coins, stars] = words(r)?;
    r.skip(16 + 4 + 8 + 16 + 8)?;
    let count = r.u32().filter(|count| *count <= MOST)?;
    let mut items = Vec::new();
    for _ in 0..count {
        if r.i32()? != ITEM {
            return None;
        }
        let shown = byte(r)? == 0;
        let [icon, _, name, count, item, _] = words(r)?;
        r.word()?;
        r.skip(4 + 1 + if trailing { 4 } else { 0 })?;
        if shown {
            items.push(Prize { item, name, icon, count });
        }
    }
    r.skip(4)?;
    Some(Bundle { coins, stars, items })
}

fn request(kind: u8, key: i32) -> Writer {
    Writer::family(39).u8(kind).i32(key).i32(-1).i32(-1)
}

/// The Go. `me` is the player's guid.
pub fn start(offer: &Offer, me: u64) -> Vec<u8> {
    match offer.battle {
        Some(instance) => Writer::new(41, 108).i32(offer.key).i32(instance).u64(me).done(),
        None => request(5, offer.key).done(),
    }
}

/// Leave a run that has started. The server answers with [`News::Removed`], mostly without a result.
pub fn quit(offer: &Offer) -> Vec<u8> {
    match offer.battle {
        Some(instance) => leave_battle(instance),
        None => request(6, offer.key).done(),
    }
}

/// What the client sends by itself when a run is removed.
pub fn removed(key: i32) -> Vec<u8> {
    request(7, key).done()
}

/// Refuse an offer, or close the result. The server keeps the run until then. Outside of a battle 26/42 ends only a
/// result and the quit after it only an offer, so the PC's client sends both too.
pub fn close(offer: &Offer) -> Vec<Vec<u8>> {
    let closed = Writer::new(26, 42).done();
    match offer.battle {
        Some(instance) => vec![leave_battle(instance), closed],
        None => vec![closed, quit(offer)],
    }
}

fn leave_battle(instance: i32) -> Vec<u8> {
    Writer::new(41, 109).i32(0).i32(instance).done()
}

/// The prize wheel has stopped. The server chose the prize before.
pub fn wheel_stopped(key: i32) -> Vec<u8> {
    request(46, key).done()
}

/// What a movie says to the server: a name and its values, apart by tabs.
pub fn say(key: i32, text: &str) -> Vec<u8> {
    request(14, key).u32(text.len() as u32 + 1).bytes(text.as_bytes()).u8(0).done()
}

/// Start a recipe's game at the station beside the player (26/24). It follows, or a chat line that
/// says why not.
pub fn craft(recipe: u32) -> Vec<u8> {
    Writer::new(26, 24).u32(recipe).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::minigame::{Goal as Row, MinigameRuns, RunMode, RunSpec, Wheel, WheelSlice, goal_activate_packet};

    fn spec() -> RunSpec {
        let mut spec = RunSpec::empty(18, kind::MATCH_THREE, RunMode::Flash { movie: "game_mining.gfx".into() });
        (spec.name_id, spec.icon_id, spec.description_id) = (7910, 909, 7911);
        spec.preload_file = "MiningAssets.txt".into();
        let slice = WheelSlice { item_id: 2739, name_id: 5, icon_id: 6, quantity: 3, gender: 0 };
        spec.reward_bundles = Wheel { coins: 40, slices: vec![slice] }.offer_bundles();
        let mut row = Row {
            id: 1, name_id: 92947, description_id: 92948, category: 1, bonus: false, stars: 2, coins: 7, total: 3,
            failure_condition: false, members_only: false,
        };
        spec.objectives.push(row.clone());
        (row.id, row.failure_condition) = (2, true);
        spec.objectives.push(row);
        spec
    }

    /// The server's own run, from the offer to the start and a quit.
    #[test]
    fn a_run_is_read_and_answered_as_the_server_writes_and_reads_it() {
        let mut runs = MinigameRuns::new(70).unwrap();
        let offered = runs.offer(spec()).unwrap().replies;
        let Some(News::Offer(offer)) = news(&offered[0]) else { panic!("no offer") };
        assert_eq!((offer.key, offer.game, offer.name, offer.icon, offer.kind), (70, 18, 7910, 909, kind::MATCH_THREE));
        assert_eq!(offer.prizes, Bundle { coins: 40, stars: 0, items: vec![Prize { item: 2739, name: 5, icon: 6, count: 3 }] });
        assert_eq!((offer.hidden, offer.micro, offer.results, offer.battle), (false, false, true, None));
        assert_eq!((offer.goals[0].total, offer.goals[0].coins, offer.goals[0].stars), (3, 7, 2));
        assert!(offer.goals[1].avoid && !offer.goals[0].avoid);
        // A cut message is refused, not half read. The last word is not read.
        for end in 0..offered[0].len() - 4 {
            assert_eq!(news(&offered[0][..end]), None, "{end}");
        }
        let started: Vec<_> = runs.handle_client(&start(&offer, 9)).unwrap().replies.iter().map(|m| news(m)).collect();
        assert!(started.contains(&Some(News::Started(70))));
        assert!(started.contains(&Some(News::Movie("game_mining.gfx".into()))));
        assert!(started.contains(&Some(News::GoalOpened { id: 1, total: 3 })));
        let gone = runs.handle_client(&quit(&offer)).unwrap();
        assert!(gone.accepted);
        assert_eq!(news(&gone.replies[0]), Some(News::Removed(70)));
        let Some(News::Offer(offer)) = news(&runs.offer(spec()).unwrap().replies[0]) else { panic!("no offer") };
        let closed = close(&offer).iter().filter(|request| runs.handle_client(request).unwrap().accepted).count();
        assert_eq!((closed, runs.current_instance_id()), (1, None), "a refused offer is gone");
        assert_eq!(news(&goal_activate_packet(&spec().objectives[0])[..6]), None);
    }

    #[test]
    fn a_movies_line_goes_both_ways_and_hostile_lengths_are_refused() {
        let line = say(70, "OnChainMsg\t3,3,4,3,5,3,");
        assert_eq!(osfr_tools::minigame::movie_text(&line).unwrap(), "OnChainMsg\t3,3,4,3,5,3,");
        assert_eq!(news(&line), Some(News::Say(70, "OnChainMsg\t3,3,4,3,5,3,".into())));
        for length in [0, 5, u32::MAX] {
            let mut bad = line.clone();
            bad[15..19].copy_from_slice(&length.to_le_bytes());
            assert_eq!(news(&bad), None, "{length}");
        }
    }
}
