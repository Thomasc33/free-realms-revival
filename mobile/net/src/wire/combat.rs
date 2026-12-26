//! Fighting: health and energy, the ability bar, blows, knockouts and the rows that say who is an
//! enemy. Layouts: the server's `encounter/wire.rs`, `opening_abilities.rs` and `abilities.rs`.
use super::{Op, Reader, Writer};
use osfr_tools::encounter::kits::KitTable;

/// Everything [`read`] knows.
pub const NEWS: [Op; 14] = [
    Op::Kind(38, 1),
    Op::Kind(38, 13),
    Op::Kind(35, 5),
    Op::Kind(35, 12),
    Op::Kind(35, 18),
    Op::Kind(35, 20),
    Op::Kind(35, 35),
    Op::Kind(32, 5),
    Op::Kind(32, 6),
    Op::Kind(32, 7),
    Op::Kind(32, 9),
    Op::Kind(36, 1),
    Op::Kind(36, 3),
    Op::Kind(36, 5),
];
/// The knockout's window opens and goes.
pub const DOWN: [Op; 2] = [Op::Kind(41, 125), Op::Kind(41, 126)];

/// The most slots a bar has, and the most rows of a 35/12.
const MAX_SLOTS: u32 = 16;
const MAX_ROWS: u32 = 4096;

/// Bits of [`News::State`].
pub const KNOCKED_OUT: u32 = 1 << 7;
pub const STUNNED: u32 = 1 << 6;

/// What the pointer says of an actor (`Resources/Cursors.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    /// An enemy of the open world, or somebody who starts a battle.
    Foe,
    /// An enemy inside a battle.
    Opponent,
    Other(u8),
    None,
}

/// One filled slot of the ability bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ability {
    pub id: i32,
    pub energy: i32,
    /// A row of `ImageSets.txt` or `Images.txt`.
    pub icon: i32,
    /// An id for [`crate::text`].
    pub name: i32,
    pub range: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blow {
    pub attacker: u64,
    pub target: u64,
    pub damage: i32,
    /// The target's health after it.
    pub health: i32,
    pub most: i32,
    pub critical: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The player's own.
    Health { now: i32, most: i32 },
    Energy { now: i32, most: i32 },
    /// Somebody else's.
    Theirs { guid: u64, now: i32, most: i32 },
    /// A heal or a wound over time. `show`: as a number too.
    Changed { source: u64, target: u64, show: bool, now: i32, most: i32, by: i32, critical: bool },
    Cursors(Vec<(u64, Cursor)>),
    /// How often somebody was knocked out, and how often they may be.
    Lives { guid: u64, used: i32, allowed: i32 },
    State { guid: u64, bits: u32 },
    Blow(Blow),
    Missed { attacker: u64, target: u64 },
    /// The large health bar of a boss.
    Boss { guid: u64, on: bool },
    /// The server did not do what was asked; an id for [`crate::text`].
    Refused(i32),
    Cast { caster: u64, ability: i32 },
    /// The bar of the job; empty for one that does not fight.
    Bar(Vec<Option<Ability>>),
}

/// `None` for a message of another kind or one that is cut short.
pub fn read(message: &[u8]) -> Option<News> {
    let mut r = Reader(message);
    let (family, kind) = (r.u16()?, r.u16()?);
    let byte = |r: &mut Reader| r.take(1).map(|b| b[0]);
    Some(match (family, kind) {
        (38, 1) => News::Health { now: r.i32()?, most: r.i32()? },
        (38, 13) => News::Energy { now: r.i32()?, most: r.i32()? },
        (35, 5) => {
            let (guid, _percent) = (r.u64()?, r.i32()?);
            let most = r.i32()?;
            News::Theirs { guid, most, now: r.i32()? }
        }
        (35, 12) => {
            let count = r.u32().filter(|count| *count <= MAX_ROWS)?;
            let rows = (0..count).map(|_| {
                let guid = r.u64()?;
                let cursor = match byte(&mut r)? {
                    0 => Cursor::None,
                    _ => match byte(&mut r)? {
                        1 => Cursor::Foe,
                        11 => Cursor::Opponent,
                        other => Cursor::Other(other),
                    },
                };
                byte(&mut r)?;
                Some((guid, cursor))
            });
            News::Cursors(rows.collect::<Option<_>>()?)
        }
        (35, 18) => News::Lives { guid: r.u64()?, used: r.i32()?, allowed: r.i32()? },
        (35, 20) => News::State { guid: r.u64()?, bits: r.u32()? },
        (35, 35) => {
            let (source, target, show) = (r.u64()?, r.u64()?, byte(&mut r)? != 0);
            let (most, now, by) = (r.i32()?, r.i32()?, r.i32()?);
            News::Changed { source, target, show, now, most, by, critical: byte(&mut r)? != 0 }
        }
        (32, 5 | 6) => News::Missed { attacker: r.u64()?, target: r.u64()? },
        (32, 7) => {
            let (attacker, _, target) = (r.u64()?, r.u64()?, r.u64()?);
            let (damage, most, _effect) = (r.i32()?, r.i32()?, r.i32()?);
            let (critical, _, _) = (byte(&mut r)? != 0, byte(&mut r)?, r.i32()?);
            News::Blow(Blow { attacker, target, damage, health: r.i32()?, most, critical })
        }
        (32, 9) => News::Boss { guid: r.u64()?, on: byte(&mut r)? != 0 },
        (36, 1) => News::Refused(r.i32()?),
        (36, 3) => {
            let caster = r.u64()?;
            r.skip(16)?;
            News::Cast { caster, ability: r.i32()? }
        }
        (36, 5) => {
            r.skip(4)?;
            let count = r.u32().filter(|count| *count <= MAX_SLOTS)?;
            News::Bar((0..count).map(|_| slot(&mut r)).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

/// A slot (`opening_abilities::ability_entry`): a 0, or 41 bytes that begin with their kind.
fn slot(r: &mut Reader) -> Option<Option<Ability>> {
    if r.i32()? == 0 {
        return Some(None);
    }
    let (id, energy, icon, name) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    r.skip(4)?;
    let [range] = r.floats()?;
    r.skip(13)?;
    Some(Some(Ability { id, energy, icon, name, range }))
}

/// The window of a knockout: the milliseconds until the player is brought back, and what standing up
/// on the spot costs.
pub fn down(message: &[u8]) -> Option<(i32, i32)> {
    let mut r = Reader(message);
    DOWN[0].matches(message).then_some(())?;
    r.skip(12)?;
    Some((r.i32()?, r.i32()?))
}

/// How long an ability rests after its use. The server says it nowhere, so this is its own table.
pub fn rest_ms(ability: i32) -> Option<u32> {
    let known = |a: &&std::sync::Arc<osfr_tools::encounter::kits::Ability>| {
        a.ability_id == ability || a.legacy_ids.contains(&ability) || a.tier_ids.values().any(|id| *id == ability)
    };
    KitTable::builtin()?.abilities().find(known).map(|a| a.recast_ms)
}

/// Use a slot of the ability bar on somebody; slot 0 is the plain attack. With target 0 the server
/// chooses.
pub fn attack(slot: i32, target: u64) -> Vec<u8> {
    Writer::new(36, 10).i32(1).i32(slot).i32(0).u64(target).done()
}

/// Get up after a knockout: for coins on the spot, or for nothing at a safe place.
pub fn revive(paid: bool) -> Vec<u8> {
    Writer::new(41, 122).u64(0).u8(paid.into()).done()
}

/// Change to another job.
pub fn job(id: i32) -> Vec<u8> {
    Writer::new(26, 13).i32(id).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::encounter::wire as server;

    #[test]
    fn the_servers_own_messages_are_read_and_cut_ones_are_not() {
        let hit = server::EnemyHit { attacker: 5, target: 9, damage: 7, target_current: 93, target_max: 100, effect: 5409, special: false, knockout: false };
        let blow = Blow { attacker: 5, target: 9, damage: 7, health: 93, most: 100, critical: false };
        let bar = Writer::new(36, 5).i32(43).i32(2).i32(3).i32(4895).i32(20).i32(14813).i32(20217).i32(4).f32(5.0);
        let bar = bar.i32(1).i32(4895).i32(0).u8(1).i32(0).done();
        let ability = Ability { id: 4895, energy: 20, icon: 14813, name: 20217, range: 5.0 };
        let cursors = Writer::new(35, 12).i32(2).u64(5).u8(1).u8(11).u8(0).u64(6).u8(0).u8(0).done();
        let changed = News::Changed { source: 1, target: 2, show: true, now: 80, most: 100, by: -5, critical: true };
        for (message, news) in [
            (server::enemy_hp(5, 40, 80), News::Theirs { guid: 5, now: 40, most: 80 }),
            (server::enemy_hit(&hit), News::Blow(blow)),
            (server::dodge(5, 9), News::Missed { attacker: 5, target: 9 }),
            (server::hitpoints(1, 2, true, 100, 80, -5, true), changed),
            (server::state(9, KNOCKED_OUT), News::State { guid: 9, bits: KNOCKED_OUT }),
            (server::cast(9, 5, 4895), News::Cast { caster: 9, ability: 4895 }),
            (cursors, News::Cursors(vec![(5, Cursor::Opponent), (6, Cursor::None)])),
            (bar, News::Bar(vec![Some(ability), None])),
        ] {
            assert_eq!(read(&message).as_ref(), Some(&news));
            // A cut message is not read, unless only what nobody reads is missing.
            assert!((0..message.len() - 5).all(|end| read(&message[..end]).is_none()));
            assert!((0..message.len()).all(|end| read(&message[..end]).is_none_or(|cut| cut == news)));
        }
        assert_eq!(down(&server::respawn_window((3, 7), 10_000, 1000)), Some((10_000, 1000)));
        assert_eq!(read(&Writer::new(36, 5).i32(43).i32(i32::MAX).done()), None);
        assert_eq!(read(&Writer::new(35, 12).i32(-1).done()), None);
    }

    #[test]
    fn requests_have_the_length_the_server_wants() {
        assert_eq!((attack(1, 7).len(), revive(true).len(), job(43).len()), (24, 13, 8));
        assert_eq!(attack(1, 7)[8..12], [1, 0, 0, 0]);
        assert_eq!(revive(true)[12], 1);
        assert!(rest_ms(i32::MIN).is_none());
    }
}
