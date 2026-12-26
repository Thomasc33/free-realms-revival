//! Pirate's Plunder, the ship battle (family 94), and the line for it (141/3).
//!
//! The client sails its own ship: `ShipCombatFrameUpdate` (00ca7480) steers it and reports where it
//! is ([`sailed`]), and the server takes that place as long as it is not too fast (`Plunder::sail`,
//! `steer` in `ship_combat.rs`). The server puts it somewhere itself only with [`News::Placed`]. It
//! sails the captains, and owns shots, damage, chests and gold.
//!
//! Layouts: `ship_combat.rs`, `ship_combat/captains.rs` and `ship_combat/battle.rs` of the server.
use super::{Op, Reader, Writer};

pub const ALL: Op = Op::Family(94);
/// The player waits in a line (141/4), and does not any more (141/5).
pub const IN_LINE: Op = Op::Kind(141, 4);
pub const OUT_OF_LINE: Op = Op::Kind(141, 5);
/// `queue_id` of `ship_combat.json`.
pub const LINE: u32 = 41;

/// What [`News::State`] says; the ones the server sends.
pub mod state {
    pub const WAITING_FOR_CLIENTS: u32 = 3;
    pub const WAITING_FOR_ASSETS: u32 = 5;
    pub const WAITING_FOR_PHYSICS: u32 = 6;
    pub const COUNTDOWN: u32 = 9;
    pub const PLAYING: u32 = 10;
    pub const GAME_OVER: u32 = 12;
    pub const EXITING: u32 = 13;
}

/// Bits for [`report`]. A later report holds the earlier bits.
pub mod ready {
    pub const CLIENTS: u32 = 0x2;
    pub const ASSETS: u32 = 0x8;
    pub const PHYSICS: u32 = 0x10;
    /// The player has read the board.
    pub const BOARD_READ: u32 = 0x800;
}

/// Bits of [`News::Condition`].
pub mod flag {
    pub const SINKING: u32 = 0x40;
    /// It stays where it is.
    pub const HELD: u32 = 0x100;
    pub const FAST: u32 = 0x1_0000;
    pub const RAPID: u32 = 0x4_0000;
}

pub const LEFT: u32 = 1;
pub const RIGHT: u32 = 2;

/// (R) More of anything in one list no server sends.
const MOST: u32 = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    /// Here a hold is unloaded and a hull repaired.
    pub bank: [f32; 3],
    pub bank_radius: f32,
    /// A model of `Models.txt`.
    pub chest: i32,
    /// In here a ship is chosen.
    pub cave: [f32; 3],
    pub cave_radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    pub at: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arena {
    pub water: f32,
    /// How long a battle lasts, in seconds.
    pub lasts: f32,
    /// By a ship's slot.
    pub docks: Vec<Dock>,
    pub pools: Vec<Pool>,
    /// The composite effects of a gun that fires and of a ship that sinks.
    pub fires: i32,
    pub sinks: i32,
}

/// The least health at which a mast looks like this.
#[derive(Clone, Debug, PartialEq)]
pub struct Damage {
    pub health: i32,
    pub mast: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ship {
    pub guid: u64,
    pub slot: u32,
    pub at: [f32; 3],
    /// Which way the bow points, as `Client::walk` has it: 0 towards +z.
    pub heading: f32,
    /// Hull, masts and flag, all standing at the ship's place.
    pub actors: Vec<String>,
    pub health: i32,
    pub hold: i32,
    /// On one side.
    pub guns: u32,
    pub damage: Vec<Damage>,
    /// `Eel`, `Cutlass`: the name for [`choose`].
    pub key: String,
    /// Metres a second, with and without the wind of a power-up.
    pub speed: f32,
    pub fast: f32,
    pub accelerates: f32,
    pub slows: f32,
    /// Radians a second, and their change.
    pub turns: f32,
    pub turn_accelerates: f32,
    pub colour: String,
    pub flag: String,
}

/// A row of the list in the cave. `name` is a text id and `icon` an image.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub key: String,
    pub name: i32,
    pub size: i32,
    pub turning: i32,
    pub guns: u32,
    pub hold: u32,
    pub icon: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    pub key: String,
    pub icon: i32,
}

/// What is told about a captain; only what changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub guid: u64,
    /// Gold and score.
    pub gold: Option<(u32, u32)>,
    pub kills: Option<u32>,
    pub choice: Option<(Vec<Model>, Vec<Flag>)>,
    pub flag: Option<String>,
    /// A name, or its text id, and a colour as 0xAARRGGBB.
    pub name: Option<(String, i32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The first sank the second. The number is how many in a row.
    Sunk(u32),
    Collected(u32),
    Scored(u32),
    ChooseShip,
    Fast,
    RapidFire,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Arena(Arena),
    State(u32),
    Ship(Box<Ship>),
    Gone(u64),
    /// Put a ship here. It is held until its next [`News::Condition`].
    Placed { guid: u64, at: [f32; 3], heading: f32 },
    /// Another ship's own report.
    Sailed { guid: u64, at: [f32; 3], heading: f32, velocity: [f32; 3] },
    Condition { guid: u64, flags: u32, health: i32, hold: u32 },
    Player(Player),
    /// A chest or a power-up lies there; `model` is of `Models.txt`.
    Pickup { id: u32, at: [f32; 3], model: i32, texture: String },
    PickupGone { id: u32 },
    Shot { id: u32, model: i32, at: [f32; 3], velocity: [f32; 3], gravity: f32 },
    /// `effect` shows what it hit; 0 is none.
    ShotGone { id: u32, effect: i32, at: [f32; 3] },
    Hit { guid: u64, damage: i32 },
    /// The player's guns that are loaded.
    Guns { left: u32, right: u32 },
    Says { line: Line, first: u64, second: u64 },
    /// The battle is over: show the board.
    Board,
}

fn point(r: &mut Reader) -> Option<[f32; 3]> {
    let [x, y, z, _] = r.floats()?;
    Some([x, y, z])
}

fn list<T>(r: &mut Reader, one: impl Fn(&mut Reader) -> Option<T>) -> Option<Vec<T>> {
    let count = r.u32().filter(|count| *count <= MOST)?;
    (0..count).map(|_| one(r)).collect()
}

/// Four rows: right, up, forward, position.
fn place(r: &mut Reader) -> Option<([f32; 3], f32)> {
    r.floats::<8>()?;
    let [x, _, z, _] = r.floats()?;
    Some((point(r)?, x.atan2(z)))
}

pub fn news(message: &[u8]) -> Option<News> {
    let mut r = Reader(message);
    if r.u16()? != 94 {
        return None;
    }
    let kind = r.u16()?;
    let r = &mut r;
    Some(match kind {
        2 => News::State(r.u32()?),
        8 => News::Player(player(r)?),
        9 => News::Ship(Box::new(ship(r)?)),
        10 => News::Gone(r.u64()?),
        11 => {
            let guid = r.u64()?;
            let (at, heading) = place(r)?;
            News::Placed { guid, at, heading }
        }
        12 => News::Arena(arena(r)?),
        16 => {
            let guid = r.u64()?;
            r.skip(1 + 8)?;
            let (at, heading) = place(r)?;
            News::Sailed { guid, at, heading, velocity: point(r)? }
        }
        17 => {
            let (guid, flags, health) = (r.u64()?, r.u32()?, r.i32()?);
            r.skip(4)?;
            News::Condition { guid, flags, health, hold: r.u32()? }
        }
        19 => {
            r.skip(8)?;
            let (right, left) = (r.u32()?, r.u32()?);
            News::Guns { left, right }
        }
        23 => News::Hit { guid: r.u64()?, damage: r.i32()? },
        24 => News::Board,
        26 => {
            let model = r.i32()?;
            r.skip(4)?;
            r.word()?;
            // The size of the rest.
            r.skip(4)?;
            let id = r.u32()?;
            r.skip(8)?;
            let [gravity] = r.floats()?;
            let velocity = point(r)?;
            r.floats::<12>()?;
            News::Shot { id, model, at: point(r)?, velocity, gravity }
        }
        27 => {
            News::ShotGone { id: r.u32()?, effect: r.i32()?, at: r.floats()? }
        }
        28 => {
            let id = r.u32()?;
            let at = r.floats()?;
            r.floats::<3>()?;
            let model = r.i32()?;
            r.skip(8)?;
            News::Pickup { id, at, model, texture: r.word()? }
        }
        29 => News::PickupGone { id: r.u32()? },
        34 => {
            let (kind, sub) = (r.u32()?, r.u32()?);
            let (first, second) = (r.u64()?, r.u64()?);
            let (value, streak) = (r.u32()?, r.u32()?);
            let line = match (kind, sub) {
                (0, 2) => Line::Fast,
                (0, 3) => Line::RapidFire,
                (1, _) => Line::Sunk(streak),
                (2, _) => Line::Collected(value),
                (3, _) => Line::Scored(value),
                (5, _) => Line::ChooseShip,
                _ => return None,
            };
            News::Says { line, first, second }
        }
        _ => return None,
    })
}

/// `zone_config`; the numbers are the bytes of `ZONE_FIELDS` before and between those used here.
fn arena(r: &mut Reader) -> Option<Arena> {
    r.word()?;
    // Three words, a flag, and the wait for the players.
    r.skip(3 * 4 + 1 + 4)?;
    let [lasts] = r.floats()?;
    // From RespawnTime to Gravity.
    r.skip(25 * 4)?;
    let [water] = r.floats()?;
    // From AllowablePhysicsDelta to ProjectileModelId.
    r.skip(22 * 4)?;
    let fires = r.i32()?;
    // From ProjectileLandImpactEffectId to ProjectileDespawnEffectRange.
    r.skip(7 * 4)?;
    let sinks = r.i32()?;
    // To RamReturnScale, four flags, the treasure's middle and a flag.
    r.skip(17 * 4 + 4 + 8 + 1)?;
    let docks = list(r, |r| {
        let bank = point(r)?;
        let [bank_radius] = r.floats()?;
        r.skip(8)?;
        let chest = r.i32()?;
        r.skip(16 + 4 + 16 + 4 + 4)?;
        let cave = point(r)?;
        let [cave_radius] = r.floats()?;
        r.skip(12)?;
        r.word()?;
        r.skip(4)?;
        r.word()?;
        r.skip(4)?;
        r.word()?;
        Some(Dock { bank, bank_radius, chest, cave, cave_radius })
    })?;
    let pools = list(r, |r| {
        let at = point(r)?;
        let [radius] = r.floats()?;
        r.skip(16 + 8)?;
        Some(Pool { at, radius })
    })?;
    Some(Arena { water, lasts, docks, pools, fires, sinks })
}

/// `create_ship`.
fn ship(r: &mut Reader) -> Option<Ship> {
    let guid = r.u64()?;
    r.skip(1)?;
    let slot = r.u32()?;
    let (at, heading) = place(r)?;
    let actors = (0..5).map(|_| r.word()).collect::<Option<Vec<_>>>()?;
    r.word()?;
    let health = r.i32()?;
    r.skip(3 * 4)?;
    let hold = r.i32()?;
    // The unloading, `SHIP_FIELDS`, a flag and four words.
    r.skip(4 + 24 * 4 + 1 + 16)?;
    let sides = list(r, |r| {
        let side = r.u32()?;
        r.skip(4 + 3 * 4 + 8 * 4 + 4 * 4 + 4 + 4)?;
        r.word()?;
        Some(side)
    })?;
    let damage = list(r, |r| {
        let (health, mast) = (r.i32()?, r.word()?);
        r.skip(4)?;
        Some(Damage { health, mast })
    })?;
    let key = r.word()?;
    let physics = r.floats::<31>()?;
    r.word()?;
    let gears = list(r, |r| {
        let gear = r.floats::<12>()?;
        r.word()?;
        Some(gear)
    })?;
    let gear = gears.first()?;
    r.word()?;
    let (colour, flag) = (r.word()?, r.word()?);
    Some(Ship {
        guid,
        slot,
        at,
        heading,
        actors: actors.into_iter().filter(|actor| !actor.is_empty()).collect(),
        health,
        hold,
        guns: sides.iter().filter(|side| **side == LEFT).count() as u32,
        damage,
        key,
        speed: physics[9],
        fast: physics[10],
        accelerates: gear[2],
        slows: gear[3],
        turns: gear[10],
        turn_accelerates: gear[7],
        colour,
        flag,
    })
}

/// UpdatePlayer: which parts follow is told by the bits after the guid.
fn player(r: &mut Reader) -> Option<Player> {
    let mut player = Player { guid: r.u64()?, ..Player::default() };
    let parts = r.u32()?;
    if parts & 1 != 0 {
        player.gold = Some((r.u32()?, r.u32()?));
        r.skip(4)?;
    }
    if parts & 2 != 0 {
        player.kills = list(r, |r| r.u32())?.first().copied();
    }
    if parts & 4 != 0 {
        let models = list(r, |r| {
            r.skip(4)?;
            let name = r.i32()?;
            r.skip(4)?;
            let (size, turning) = (r.i32()?, r.i32()?);
            let (guns, hold, icon) = (r.u32()?, r.u32()?, r.i32()?);
            Some(Model { key: r.word()?, name, size, turning, guns, hold, icon })
        })?;
        let flags = list(r, |r| {
            r.skip(8)?;
            let icon = r.i32()?;
            Some(Flag { key: r.word()?, icon })
        })?;
        player.choice = Some((models, flags));
    }
    if parts & 8 != 0 {
        r.word()?;
        r.skip(8)?;
        player.flag = Some(r.word()?);
    }
    if parts & 16 != 0 {
        r.skip(12)?;
        let name = format!("{} {}", r.word()?, r.word()?).trim().to_owned();
        let id = r.i32()?;
        r.skip(4)?;
        player.name = Some((name, id, r.u32()?));
    }
    Some(player)
}

pub fn report(bits: u32) -> Vec<u8> {
    Writer::new(94, 3).u32(bits).done()
}

/// The own ship, as this app sails it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Course {
    pub at: [f32; 3],
    pub heading: f32,
    /// Metres a second towards the bow.
    pub speed: f32,
    /// Radians a second.
    pub turning: f32,
    pub throttle: f32,
}

/// Where the own ship is, as `ship_physics` in the server's `captains.rs`. `stamp`: milliseconds.
pub fn sailed(guid: u64, stamp: u64, course: &Course) -> Vec<u8> {
    let (x, z) = course.heading.sin_cos();
    let [px, py, pz] = course.at;
    let speed = course.speed;
    let rows = [
        [z, 0.0, -x, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [x, 0.0, z, 0.0],
        [px, py, pz, 1.0],
        [x * speed, 0.0, z * speed, 0.0],
    ];
    let steering = course.turning.signum() * f32::from(course.turning != 0.0);
    let values = rows.into_iter().flatten().chain([course.turning, course.throttle, steering]);
    values.fold(Writer::new(94, 16).u64(guid).u8(0).u64(stamp), Writer::f32).u32(0).done()
}

/// Fire the guns of a side, [`LEFT`] or [`RIGHT`], those that are loaded.
pub fn fire(side: u32) -> Vec<u8> {
    Writer::new(94, 20).bytes(&[0; 16]).u32(side).done()
}

/// Take another ship or flag, in the cave. An empty `ship` keeps the one there is.
pub fn choose(ship: &str, flag: &str) -> Vec<u8> {
    Writer::new(94, 21).text(ship).text(flag).done()
}

/// Wait for a battle with whoever else comes. Alone it starts after a short wait.
pub fn join() -> Vec<u8> {
    Writer::new(141, 3).bytes(&[0; 12]).u32(LINE).done()
}

pub fn leave_line(request: u64) -> Vec<u8> {
    osfr_tools::matchmaking::encode_cancel_match_request(request)
}

/// The request of a row of the line, when it is for this battle: from [`IN_LINE`] or [`OUT_OF_LINE`].
pub fn in_line(message: &[u8]) -> Option<u64> {
    if !IN_LINE.matches(message) && !OUT_OF_LINE.matches(message) {
        return None;
    }
    let mut r = Reader(&message[4..]);
    let request = r.u64()?;
    r.skip(4)?;
    (r.u32()? == LINE).then_some(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::{matchmaking, ship_combat as server};

    fn content() -> server::Content {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/osfr-tools/data/content");
        server::Content::load(folder.as_ref()).unwrap().unwrap()
    }

    /// Everything the server sends on a Go, read from its own writers and content.
    #[test]
    fn the_battle_is_read_as_the_server_writes_it() {
        let content = content();
        let mut messages = Vec::new();
        for place in &content.arenas {
            let whole = server::zone_config(place, &content.zone_config, &content.colours, &content.treasure, &[]);
            let Some(News::Arena(arena)) = news(&whole) else { panic!("no arena") };
            assert_eq!((arena.water, arena.lasts, arena.docks.len()), (53.6, 540.0, place.docks.len()));
            let effect = |key: &str| content.zone_config[key] as i32;
            assert_eq!((arena.fires, arena.sinks), (effect("ProjectileFireEffectId"), effect("ShipSinkEffectId")));
            assert_eq!(arena.docks[1].bank, place.docks[1].bank);
            assert_eq!((arena.docks[1].cave, arena.docks[1].cave_radius), (place.docks[1].enter, 20.0));
            assert_eq!((arena.docks[1].chest, arena.docks[1].bank_radius), (1923, 25.0));
            assert_eq!(arena.pools[0].at, place.whirlpools[0].vortex);
            messages.push(whole);
        }
        let ship = content.fleet_ship("Eel").unwrap();
        let whole = server::create_ship(9, 3, [1.0, 2.0, 3.0], &ship, "pir_red");
        let Some(News::Ship(read)) = news(&whole) else { panic!("no ship") };
        assert_eq!((read.guid, read.slot, read.at, read.heading), (9, 3, [1.0, 2.0, 3.0], 0.0));
        assert_eq!((read.health, read.hold, read.guns, read.speed, read.fast), (70, 4, 4, 26.0, 34.0));
        assert!((read.turns - 90f32.to_radians()).abs() < 0.001 && read.accelerates == 10.0 && read.slows == 5.0);
        assert_eq!((read.key.as_str(), read.colour.as_str(), read.flag), ("Eel", "pir_red", ship.flag.clone()));
        // A small ship has fewer masts, and the empty places are left out.
        let parts = ship.actors.iter().filter(|actor| !actor.is_empty()).count();
        assert_eq!((read.actors.len(), read.damage.len()), (parts, ship.damage_states.len()));
        messages.push(whole);

        let whole = server::ship_lists(9, &content.fleet, &content.decals);
        let Some(News::Player(read)) = news(&whole) else { panic!("no lists") };
        let (models, flags) = read.choice.unwrap();
        assert_eq!((models.len(), flags.len()), (content.fleet.len(), content.decals.len()));
        assert_eq!((models[1].key.as_str(), models[1].guns, models[1].icon), ("Cutlass", 12, 29287));
        assert_eq!((flags[0].key.as_str(), flags[0].icon), ("skullx01", 4859));
        messages.push(whole);

        let whole = server::player_card(9, "Ann Bonny", &ship, content.decals.first(), "pir_red");
        let Some(News::Player(read)) = news(&whole) else { panic!("no card") };
        assert_eq!((read.name.unwrap().0.as_str(), read.flag.as_deref()), ("Ann Bonny", Some("skullx01")));
        messages.push(whole);
        let Some(News::Player(read)) = news(&server::player_gold(9, 6500, 2, 3250)) else { panic!("no gold") };
        assert_eq!((read.gold, read.kills), (Some((6500, 13000)), Some(2)));

        let chest = server::create_pickup(4, [5.0, 6.0, 7.0], &content.treasure);
        let texture = "pir_gold".to_owned();
        assert_eq!(news(&chest), Some(News::Pickup { id: 4, at: [5.0, 6.0, 7.0], model: 1786, texture }));
        messages.push(chest);
        let small = [
            (server::game_state(10), News::State(state::PLAYING)),
            (server::reset_ship(9, [1.0, 2.0, 3.0], 5.0), News::Placed { guid: 9, at: [1.0, 2.0, 3.0], heading: 0.0 }),
            (server::player_state(9, 60, 3), News::Condition { guid: 9, flags: 0, health: 60, hold: 3 }),
            (server::destroy_pickup(4, true), News::PickupGone { id: 4 }),
            (server::destroy_ship(9), News::Gone(9)),
            (server::open_ship_selection(9), News::Says { line: Line::ChooseShip, first: 9, second: 9 }),
            (server::player_awards(), News::Board),
        ];
        for (message, told) in small {
            assert_eq!(news(&message), Some(told));
        }
        // Cut messages are refused or, past what is read, the same; none panics.
        for message in &messages {
            for end in 0..message.len().min(1500) {
                let _ = news(&message[..end]);
            }
            assert_eq!(news(&message[..message.len() / 2]), None);
        }
        for kind in 0..40 {
            for fill in [0, 1, 0xff] {
                for length in [0, 1, 7, 8, 40, 200, 2000] {
                    let mut message = vec![94, 0, kind, 0];
                    message.resize(4 + length, fill);
                    let _ = (news(&message), in_line(&message));
                }
            }
        }
    }

    #[test]
    fn the_server_reads_what_the_captain_does() {
        let course = Course { at: [1.0, 53.6, 3.0], heading: 0.5, speed: 10.0, turning: -0.2, throttle: 1.0 };
        let sent = sailed(9, 77, &course);
        assert_eq!(server::ship_position(&sent), Some((9, course.at)));
        let (bow, velocity) = server::ship_motion(&sent).unwrap();
        assert!((bow[0].atan2(bow[2]) - 0.5).abs() < 0.001);
        assert!((velocity[0].hypot(velocity[2]) - 10.0).abs() < 0.001);
        let Some(News::Sailed { guid: 9, at, heading, .. }) = news(&sent) else { panic!("not sailed") };
        assert!(at == course.at && (heading - 0.5).abs() < 0.001);
        assert_eq!(server::fired_side(&fire(RIGHT)), Some(RIGHT));
        assert_eq!(server::client_states(&report(ready::ASSETS)), Some(8));
        assert_eq!(server::selected_ship(&choose("Eel", "spyglass")), Some(("Eel".into(), "spyglass".into())));
        assert_eq!(matchmaking::join_queue_id(&join()), content().queue.map(|queue| queue.queue_id));
        let row = matchmaking::encode_request_record(4, 5, LINE, 9, 0);
        assert_eq!(in_line(&row), Some(5));
        assert_eq!(in_line(&matchmaking::encode_request_record(4, 5, LINE + 1, 9, 0)), None);
        assert_eq!(matchmaking::decode_cancel_match_request(&leave_line(5)).unwrap(), 5);
    }
}
