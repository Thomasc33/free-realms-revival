//! Houses: the player's list, what stands in the one they are in, and the requests that change it.
//! Layouts are the server's own codecs (`osfr_tools::housing_native`); requests follow the readers
//! in `osfr_tools::housing_service` (`decode_request`, `surfaces::decode`).
use super::{Op, Reader, Writer};
use osfr_tools::housing_native::{self as native, HousingPacket};

pub use osfr_tools::housing_service::fixture_actor_guid as actor;

const FAMILY: u16 = 127;
/// What [`read`] understands.
pub const WANTS: [Op; 3] = [Op::Family(FAMILY), SURFACE, SURFACE_GONE];
const SURFACE: Op = Op::Kind(35, 46);
const SURFACE_GONE: Op = Op::Kind(35, 48);

/// Whether a guid names a wall or floor of the house itself, or the actor that stands for it
/// (the server's `housing_service::surfaces::fixture_guid`).
pub fn is_surface(guid: u64) -> bool {
    guid >> 56 == 0x7e
}

/// Where a piece stands: metres, and radians of turn, pitch and roll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub at: [f32; 3],
    pub turn: [f32; 3],
    pub scale: f32,
}

impl Place {
    fn new([x, y, z, _]: [f32; 4], [yaw, pitch, roll, _]: [f32; 4], scale: f32) -> Option<Self> {
        let place = Self { at: [x, y, z], turn: [yaw, pitch, roll], scale };
        place.at.iter().chain(&place.turn).chain([&scale]).all(|value| value.is_finite()).then_some(place)
    }
}

/// A row of the list of houses. `name` is an id for [`crate::text`], `icon` one image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct House {
    pub id: u64,
    pub name: i32,
    pub icon: i32,
    pub pieces: i32,
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub id: u64,
    /// The item it was; 0 while only the house's record is known.
    pub item: i32,
    pub tint: i32,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Wall,
    Floor,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Houses(Vec<House>),
    /// The house the player is in now, before its pieces. `areas` are pairs of corners in which
    /// things may stand.
    Inside {
        id: u64,
        name: i32,
        most: u32,
        areas: Vec<[[f32; 3]; 2]>,
    },
    /// The state of the house: whether it can be edited, and how many pieces it has.
    State {
        editing: bool,
        pieces: i32,
    },
    /// Items that can be put down, as [`crate::wire::items::Stack::item`]s. Only sent on entering.
    Placeable(Vec<i32>),
    Piece(Piece),
    Gone(u64),
    /// The server's answer to [`shift`], by the piece's [`actor`].
    Moved {
        actor: u64,
        at: [f32; 3],
        turn: [f32; 3],
    },
    /// The answer to [`choose`]: [`place`] may follow.
    Chosen(u32),
    /// The house is full.
    Full,
    /// Why the player is not let in.
    Refused(u32),
    /// A part of the house, by its number in the terrain files, got a texture and the id of a tint,
    /// or its own look back.
    Finish {
        object: u32,
        look: Option<(String, i32)>,
    },
}

/// Whether a line of the server refuses a change of a house: the words of
/// `housing_service::ServiceError::denial_message`.
pub fn refused(line: &str) -> bool {
    const WORDS: [&str; 17] = [
        "Only the lot owner can edit this lot.",
        "This lot is locked.",
        "Fixture limit reached.",
        "That position is outside the build area.",
        "That item is already placed.",
        "That fixture is no longer on this lot.",
        "That placement is not valid.",
        "That item is not in this character's inventory.",
        "That fixture selection is no longer available.",
        "That item has no placeable fixture definition.",
        "That house is unavailable.",
        "Enter edit mode before changing fixtures.",
        "This lot has no customizable wall or floor.",
        "That item doesn't match this wall or floor.",
        "Enter a lot before editing it.",
        "The inventory could not apply that change.",
        "Fixture placement denied.",
    ];
    WORDS.contains(&line)
}

/// `None` for what is not about houses or cannot be read.
pub fn read(message: &[u8]) -> Option<News> {
    if SURFACE.matches(message) || SURFACE_GONE.matches(message) {
        return finish(message);
    }
    if !Op::Family(FAMILY).matches(message) {
        return None;
    }
    let body = message.get(2..)?;
    let kind = u16::from_le_bytes([*body.first()?, *body.get(1)?]);
    Some(match kind {
        native::SUB_INSTANCE_LIST => {
            let list = native::InstanceList::decode(body).ok()?;
            let house = |row: native::PlayerHousingInstanceInfo| House {
                id: row.instance_guid,
                name: row.name_id,
                icon: row.icon_id,
                pieces: row.fixture_count,
                locked: row.is_locked,
            };
            News::Houses(list.records.into_iter().map(house).collect())
        }
        46 => News::Refused(Reader(body.get(2..)?).u32()?),
        _ => match HousingPacket::decode(body).ok()? {
            HousingPacket::InstanceData(house) => {
                let corner = |[x, y, z, _]: [f32; 4]| [x, y, z];
                let areas = house.build_areas.into_iter().map(|area| area.map(corner));
                News::Inside {
                    id: house.house_guid,
                    name: house.name_id as i32,
                    most: house.max_fixtures,
                    areas: areas.filter(|area| area.iter().flatten().all(|value| value.is_finite())).collect(),
                }
            }
            HousingPacket::HouseInfo(info) => {
                News::State { editing: info.in_edit_mode, pieces: info.cur_fixture_count }
            }
            HousingPacket::FixtureItemList(list) => {
                News::Placeable(list.items.into_iter().map(|item| item.item_definition_id).collect())
            }
            HousingPacket::FixtureUpdate(update) => {
                let one = update.instance;
                // The record of the floor itself, which the first client needs for its menu.
                (!is_surface(one.guid)).then_some(())?;
                News::Piece(Piece {
                    id: one.guid,
                    item: update.info.item_definition_id,
                    tint: one.tint_id,
                    place: Place::new(one.position, one.rotation, one.scale)?,
                })
            }
            HousingPacket::FixtureRemove(gone) => News::Gone(gone.fixture_guid),
            HousingPacket::FixtureAsset(asset) => News::Chosen(asset.selection_id),
            HousingPacket::PositionUpdate(moved) => {
                let place = Place::new(moved.position, moved.orientation, 1.0)?;
                News::Moved { actor: moved.actor_guid, at: place.at, turn: place.turn }
            }
            HousingPacket::PlacementDenied(_) => News::Full,
            _ => return None,
        },
    })
}

/// 35/46 and 35/48 (`housing_native::Customization::actor_packet`).
fn finish(message: &[u8]) -> Option<News> {
    let mut r = Reader(message.get(4..)?);
    let guid = r.u64().filter(|guid| is_surface(*guid))?;
    r.skip(4)?;
    let (_, _, tint, texture) = (r.word()?, r.word()?, r.i32()?, r.word()?);
    let look = (SURFACE.matches(message) && !texture.is_empty()).then_some((texture, tint));
    Some(News::Finish { object: guid as u32, look })
}

/// The list of a player's houses, sent back as [`News::Houses`]. The first time ever it comes with a
/// free house.
pub fn houses() -> Vec<u8> {
    Writer::new(FAMILY, 23).done()
}

pub fn enter(house: u64) -> Vec<u8> {
    Writer::new(FAMILY, 19).u64(house).u32(0).u8(0).done()
}

/// Back to where the player was before.
pub fn leave() -> Vec<u8> {
    Writer::new(FAMILY, 10).done()
}

pub fn edit(on: bool) -> Vec<u8> {
    Writer::new(FAMILY, 6).u8(on.into()).done()
}

/// Name the bag entry that [`place`] puts down.
pub fn choose(stack: i32) -> Vec<u8> {
    Writer::new(FAMILY, 1).i32(stack).u32(0).u32(0).u8(0).done()
}

pub fn place(stack: i32, place: &Place) -> Vec<u8> {
    spot(Writer::new(FAMILY, 2).i32(stack), place).f32(place.scale).done()
}

pub fn shift(piece: u64, place: &Place) -> Vec<u8> {
    spot(Writer::new(FAMILY, 5).u64(piece), place).bytes(&[0; 24]).done()
}

fn spot(writer: Writer, place: &Place) -> Writer {
    let ([x, y, z], [yaw, pitch, roll]) = (place.at, place.turn);
    [x, y, z, 1.0, yaw, pitch, roll, 0.0].into_iter().fold(writer, Writer::f32)
}

/// Back into the bag.
pub fn take(piece: u64) -> Vec<u8> {
    Writer::new(FAMILY, 3).u64(piece).done()
}

pub fn take_all() -> Vec<u8> {
    Writer::new(FAMILY, 4).done()
}

/// Paper the walls or lay the floor with a bag entry, or with `None` get the house's own look back.
pub fn cover(surface: Surface, stack: Option<i32>) -> Vec<u8> {
    let writer = match stack {
        Some(stack) => Writer::new(FAMILY, 59).i32(stack),
        None => Writer::new(FAMILY, 60),
    };
    writer.text("Exterior").text(if surface == Surface::Wall { "Wall" } else { "Floor" }).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::server::housing_service::{Request, decode_request, enter_failed};

    fn packet(news: HousingPacket) -> Vec<u8> {
        news.encode_inner().unwrap()
    }

    fn samples() -> Vec<Vec<u8>> {
        let instance = native::FixtureInstance {
            guid: 0x7f00_0000_0000_0009,
            position: [1.0, 2.0, 3.0, 1.0],
            rotation: [0.5, 0.0, 0.0, 0.0],
            scale: 1.0,
            tint_id: 4,
            ..Default::default()
        };
        let info = native::FixtureInstanceInfo {
            fixture_guid: instance.guid,
            item_definition_id: 2760,
            coupling: native::CouplingDisplay { id: 0, npc_guids: vec![], composite_effect: 0, effect_type: 0 },
        };
        let update = native::FixtureUpdate {
            instance,
            info: info.clone(),
            definition: Default::default(),
            unknown_guids: vec![],
            words: [0; 3],
        };
        let mut floor = update.clone();
        floor.instance.guid = 0x7e00_0000_0000_0009;
        let moved = native::PositionUpdate { actor_guid: 5, position: [1.0; 4], orientation: [2.0, 0.0, 0.0, 0.0] };
        let mut surface = Writer::new(35, 46).u64(0x7e80_0000_0000_0007).i32(2).text("customization").text("dyetint");
        surface = surface.i32(249).text("hsg_cust_wall_flames_01.dds");
        vec![
            packet(HousingPacket::FixtureUpdate(update)),
            packet(HousingPacket::PositionUpdate(moved)),
            packet(HousingPacket::FixtureRemove(native::FixtureRemove { fixture_guid: 9 })),
            surface.done(),
            enter_failed(3),
            packet(HousingPacket::FixtureItemList(native::FixtureItemList {
                items: vec![info],
                definitions: vec![],
                words: vec![],
            })),
            packet(HousingPacket::FixtureUpdate(floor)),
        ]
    }

    #[test]
    fn the_servers_records_are_read() {
        let read: Vec<_> = samples().iter().map(|sample| read(sample)).collect();
        let place = Place { at: [1.0, 2.0, 3.0], turn: [0.5, 0.0, 0.0], scale: 1.0 };
        assert_eq!(read[0], Some(News::Piece(Piece { id: 0x7f00_0000_0000_0009, item: 2760, tint: 4, place })));
        assert_eq!(read[1], Some(News::Moved { actor: 5, at: [1.0; 3], turn: [2.0, 0.0, 0.0] }));
        assert_eq!(read[2], Some(News::Gone(9)));
        let look = Some(("hsg_cust_wall_flames_01.dds".into(), 249));
        assert_eq!(read[3], Some(News::Finish { object: 7, look }));
        assert_eq!(read[4], Some(News::Refused(3)));
        assert_eq!(read[5], Some(News::Placeable(vec![2760])));
        // The record of the house's own floor is not a piece of furniture.
        assert_eq!(read[6], None);
    }

    #[test]
    fn broken_records_are_refused() {
        for sample in samples() {
            for end in 0..sample.len() {
                read(&sample[..end]);
            }
            for at in 2..sample.len() {
                let mut broken = sample.clone();
                broken[at] = 0xff;
                read(&broken);
            }
        }
        for kind in 0..=80u8 {
            read(&[127, 0, kind, 0]);
            read(&[[127, 0, kind, 0].as_slice(), &[0xff; 200]].concat());
        }
        // Not a number, after the family, the kind and the guid.
        let mut moved = samples().swap_remove(1);
        moved[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(read(&moved), None);
    }

    #[test]
    fn the_server_reads_every_request() {
        let spot = Place { at: [1.0, 2.0, 3.0], turn: [0.5, 0.0, 0.0], scale: 1.0 };
        let read = |request: Vec<u8>| decode_request(&request).unwrap();
        assert_eq!(read(houses()), Request::RequestGrant);
        assert_eq!(read(enter(7)), Request::Enter { house_guid: 7 });
        assert_eq!(read(leave()), Request::Leave);
        assert_eq!(read(edit(true)), Request::SetEditMode { in_edit_mode: true });
        assert!(matches!(read(choose(9)), Request::PlaceFixtureRequest { selection_id: 9, .. }));
        let Request::Place { selection_id: 9, transform } = read(place(9, &spot)) else { panic!("not placed") };
        assert_eq!((transform.position, transform.rotation), ([1.0, 2.0, 3.0, 1.0], [0.5, 0.0, 0.0, 0.0]));
        assert_eq!(transform.scale, 1.0);
        assert!(matches!(read(shift(8, &spot)), Request::Move { fixture_guid: 8, .. }));
        assert_eq!(read(take(8)), Request::Pickup { fixture_guid: 8 });
        assert_eq!(read(take_all()), Request::PickupAll);
        assert!(matches!(read(cover(Surface::Wall, Some(3))), Request::Finish { instance_id: Some(3), .. }));
        assert!(matches!(read(cover(Surface::Floor, None)), Request::Finish { instance_id: None, .. }));
    }
}
