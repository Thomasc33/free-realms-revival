//! The player's karts and derby cars, and the garage where one is chosen (families 137 and 139).
//! The server's own writers are in `osfr_tools::vehicle_parts`.
use super::{Op, Reader};
use osfr_tools::{startup_selfdata::try_parse_self, vehicle_parts};

/// The player's own record, at the entry to the world.
pub const RECORD: Op = Op::Family(12);
pub const OFFER: Op = Op::Kind(41, 114);
pub const LOADOUTS: Op = Op::Family(137);
pub const FAMILY: Op = Op::Family(139);
/// The row of the Games window (`activity_catalogue.json`) that leads there.
pub const ACTIVITY: u32 = 1079;
/// The types of a [`select`].
pub const KART: u32 = 1;
pub const DERBY: u32 = 2;
/// (R) More cars than anybody can own.
const MOST: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Car {
    pub id: u32,
    /// An id for [`crate::text`].
    pub name: i32,
    /// An image set.
    pub icon: i32,
    /// Its row in the client's `VehicleItemClasses.txt`.
    pub vehicle: i32,
    /// What is fitted in each [`slot`]: the number of a bag entry, 0 for nothing.
    pub slots: [u32; vehicle_parts::SLOTS],
}

/// The places for parts, as the client's `VehicleGarage.AllowedSlots`. In 0 is the body, which stays.
pub mod slot {
    pub const ALL: [(u32, &str); 7] =
        [(1, "Engine"), (2, "Boost"), (3, "Steering"), (4, "Traction"), (5, "Slot A"), (6, "Slot B"), (8, "Decal")];

    /// Whether nothing may be there (`vehicle_parts::removable`).
    pub fn may_be_empty(slot: u32) -> bool {
        osfr_tools::vehicle_parts::removable(slot)
    }
}

/// The item classes that each vehicle takes, from the client's `VehicleItemClasses.txt`: a part fits when
/// its class is among them (`00c2cb80`).
pub fn classes(table: &str) -> Vec<(i32, i32)> {
    let row = |line: &str| {
        let mut cells = line.split('^').map(|cell| cell.trim().parse().ok());
        Some((cells.next()??, cells.next()??))
    };
    table.lines().filter_map(row).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message<'a> {
    Cars(Vec<Car>),
    /// The car on show: its definition, its number among the player's (0 for none of them), its type.
    Shown { definition: &'a [u8], id: u32, kind: u32 },
    /// The part in one slot of a car is another now.
    Fitted { car: u32, slot: u32, item: u32 },
    /// The picture on the car on show, an alias of its models.
    Decal(&'a str),
}

fn cars(mut r: Reader) -> Option<Vec<Car>> {
    r.skip(4)?;
    let count = r.u32().filter(|count| *count <= MOST)?;
    let one = |r: &mut Reader| {
        let id = r.u32()?;
        r.skip(4)?;
        let vehicle = r.i32()?;
        (r.u32()? as usize == vehicle_parts::SLOTS).then_some(())?;
        let mut slots = [0; vehicle_parts::SLOTS];
        for slot in &mut slots {
            *slot = r.u32()?;
        }
        r.skip(4)?;
        let name = r.i32()?;
        r.skip(4)?;
        let icon = r.i32()?;
        r.skip(4 + 1)?;
        Some(Car { id, name, icon, vehicle, slots })
    };
    (0..count).map(|_| one(&mut r)).collect()
}

/// The cars in a [`RECORD`], and the chosen kart and derby car.
pub fn at_entry(record: &[u8]) -> Option<(Vec<Car>, [u32; 2])> {
    // The server's own reader wants the tunnel's seven bytes back.
    let length = u32::try_from(record.len()).ok()?;
    let data = try_parse_self(&[&[5, 0, 1], &length.to_le_bytes()[..], record].concat()).ok()?;
    let list = data.post_effect_tail.get(vehicle_parts::LOGIN_TAIL.start..)?;
    Some((cars(Reader(list))?, data.account.active_vehicle_loadouts))
}

pub fn message(packet: &[u8]) -> Option<Message<'_>> {
    match packet {
        [137, 0, 3, list @ ..] => cars(Reader(list)).map(Message::Cars),
        [137, 0, 2, body @ ..] if body.len() == 12 => {
            let mut r = Reader(body);
            Some(Message::Fitted { car: r.u32()?, slot: r.u32()?, item: r.u32()? })
        }
        [139, 0, 4, 0, body @ ..] => {
            let mut r = Reader(body);
            let length = r.u32()? as usize;
            std::str::from_utf8(r.take(length)?).ok().map(Message::Decal)
        }
        [139, 0, 2, 0, body @ ..] => {
            // Behind the definition: the count of the part textures (none), the car and the type filter.
            let (definition, end) = body.split_at_checked(body.len().checked_sub(12)?)?;
            let mut r = Reader(end);
            r.skip(4)?;
            Some(Message::Shown { definition, id: r.u32()?, kind: r.u32()?.checked_sub(8)? })
        }
        _ => None,
    }
}

/// Whether the server offers the way into the garage: details of an encounter (41/114) of kind 12, found
/// as the server finds the place of the kind when it writes them (`garage_frame`).
pub fn offered(packet: &[u8]) -> bool {
    const GARAGE: [u8; 9] = [12, 0, 0, 0, 0, 0, 0, 0, 1];
    OFFER.matches(packet) && packet.windows(GARAGE.len()).any(|bytes| bytes == GARAGE)
}

/// Which car is on show?
pub fn show() -> Vec<u8> {
    vec![139, 0, 1, 0]
}

/// Race with this car from now on.
pub fn select(id: u32, kind: u32) -> Vec<u8> {
    [&[139, 0, 5, 0][..], &id.to_le_bytes(), &kind.to_le_bytes()].concat()
}

/// Put this bag entry into the car on show, in the slot it is made for. The server answers with
/// [`Message::Fitted`], or not at all when it refuses.
pub fn fit(item: u32) -> Vec<u8> {
    [&[139, 0, 3, 0][..], &item.to_le_bytes()].concat()
}

/// Leave this slot of the car on show empty.
pub fn take_out(slot: u32) -> Vec<u8> {
    [&[139, 0, 6, 0][..], &slot.to_le_bytes()].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vehicle_parts::{Request, config, request};

    #[test]
    fn the_garage_speaks_the_servers_language() {
        assert_eq!(request(&show()), Some(Request::Config));
        assert_eq!(request(&select(3, DERBY)), Some(Request::Select { id: 3, kind: 2 }));
        assert_eq!(request(&fit(70)), Some(Request::Equip(70)));
        assert_eq!(request(&take_out(5)), Some(Request::Remove(5)));
        assert_eq!(message(&vehicle_parts::slot_update(7, 1, 70)), Some(Message::Fitted { car: 7, slot: 1, item: 70 }));
        assert_eq!(message(&vehicle_parts::decal("skull")), Some(Message::Decal("skull")));
        assert!((0..13).all(|end| message(&vehicle_parts::decal("skull")[..end]).is_none()));
        assert_eq!(classes("#VEHICLE_ID^ITEM_CLASS_ID^\n2^75^\r\n2^77^\n9^\n"), [(2, 75), (2, 77)]);
        let shown = config(&[1, 2, 3], 7, 9);
        assert_eq!(message(&shown), Some(Message::Shown { definition: &[1, 2, 3], id: 7, kind: KART }));
        let mut list = vec![137, 0, 3, 2, 0, 0, 0, 1, 0, 0, 0];
        for word in [5, 5, 2, 16].into_iter().chain(1..17).chain([48308, 141855, 141856, 2226, 103]) {
            list.extend(i32::to_le_bytes(word));
        }
        list.push(0);
        assert_eq!(message(&list), Some(Message::Cars(vec![Car {
            id: 5,
            name: 141855,
            icon: 2226,
            vehicle: 2,
            slots: std::array::from_fn(|i| i as u32 + 1),
        }])));
        for cut in 0..list.len() {
            assert_eq!(message(&list[..cut]), None);
        }
        list[7..11].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(message(&list), None);
        assert_eq!(message(&shown[..9]), None);
    }
}
