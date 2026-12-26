//! The map: the places the Atlas shows (57), travel between them (90, 122), and the path to a goal
//! (98). Layouts: `restoration/piece_077.rs` and `pathing.rs` of the server.
use super::{Op, Reader, Writer};

pub const PLACES: Op = Op::Family(57);
/// The server opens a window of the client by a script, such as the map at a warpstone.
pub const SCRIPT: Op = Op::Byte(47, 7);
pub const PATH: Op = Op::Byte(98, 2);

/// The longest way the server is asked for, in metres.
pub const PATH_REACH: f32 = 300.0;
const MAX_NODES: u32 = 256;
const MAX_PLACES: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A stone the player has found, which can be travelled to.
    Warpstone,
    /// One still to be found.
    Unfound,
    Battle,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: i32,
    /// Texts, for [`crate::text`].
    pub name: i32,
    pub about: i32,
    pub at: [f32; 3],
    pub icon: i32,
    pub kind: Kind,
    pub travel: bool,
}

/// Every place, replacing those before.
pub fn places(message: &[u8]) -> Option<Vec<Place>> {
    PLACES.matches(message).then_some(())?;
    let mut r = Reader(message.get(6..)?);
    let mut all = Vec::new();
    // A byte 1 before each row, and 0 after the last.
    while r.take(1)?[0] != 0 && all.len() < MAX_PLACES {
        all.push(place(&mut r)?);
    }
    Some(all)
}

/// `PointOfInterestDefinition`, reader `00b98b70`.
fn place(r: &mut Reader) -> Option<Place> {
    let (id, name) = (r.i32()?, r.i32()?);
    r.skip(4)?;
    let at = r.floats()?;
    r.skip(4)?;
    let icon = r.i32()?;
    let kind = match r.i32()? {
        7 => Kind::Warpstone,
        8 => Kind::Unfound,
        3 => Kind::Battle,
        _ => Kind::Other,
    };
    let about = r.i32()?;
    r.skip(8)?;
    let travel = r.i32()? > 0 && kind != Kind::Unfound;
    r.word()?;
    r.skip(4)?;
    Some(Place { id, name, about, at, icon, kind, travel })
}

/// Travel to a place of the list.
pub fn travel(place: i32) -> Vec<u8> {
    Writer::family(90).i32(place).done()
}

/// "Teleport to Safety": the nearest warpstone found.
pub fn safety() -> Vec<u8> {
    Writer::family(122).done()
}

/// Whether the server wants the map open (`Atlas.Show`).
pub fn opens(message: &[u8]) -> bool {
    SCRIPT.matches(message) && message.windows(5).any(|part| part == b"Atlas")
}

/// Ask for the way to a goal: `ClientPathRequestPacket` as `0091b8d0` writes it, kind 1.
pub fn ask_path(me: u64, from: [f32; 3], to: [f32; 3]) -> Vec<u8> {
    let place = |request: Writer, at: [f32; 3]| at.into_iter().fold(request, Writer::f32).f32(1.0);
    let request = Writer::family(98).u8(1).u64(me).u32(1).u32(0);
    place(place(request, from), to).u32(0).done()
}

/// The way, from the start to the goal. Empty when the server knows none.
pub fn path(message: &[u8]) -> Option<Vec<[f32; 3]>> {
    let mut r = Reader(message.get(3..).filter(|_| PATH.matches(message))?);
    let (_kind, _aux, count) = (r.u32()?, r.u32()?, r.u32()?);
    (count <= MAX_NODES).then_some(())?;
    (0..count).map(|_| r.floats::<4>().map(|[x, y, z, _]| [x, y, z])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_and_the_places_are_read_or_refused_whole() {
        let asked = ask_path(7, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
        assert_eq!(asked.len(), 55, "as the server demands");
        let node = |w: Writer, x: f32| w.f32(x).f32(0.0).f32(2.0).f32(1.0);
        let reply = |count: u32| node(node(Writer::family(98).u8(2).u32(1).u32(0).u32(count), 5.0), 6.0).done();
        assert_eq!(path(&reply(2)), Some(vec![[5.0, 0.0, 2.0], [6.0, 0.0, 2.0]]));
        assert_eq!((path(&reply(3)), path(&reply(u32::MAX)), path(&[98, 0, 2])), (None, None, None));
        assert_eq!(path(&reply(1)).map(|way| way.len()), Some(1));
        let row = Writer::family(57).u32(0).u8(1).i32(3).i32(30).i32(0).f32(1.0).f32(2.0).f32(3.0).f32(0.0);
        let row = row.i32(9).i32(7).i32(31).u64(0).i32(210).text("sacredgrove").i32(0);
        let stone = Place { id: 3, name: 30, about: 31, at: [1.0, 2.0, 3.0], icon: 9, kind: Kind::Warpstone, travel: true };
        assert_eq!((places(&row.clone().done()), places(&row.u8(0).done())), (None, Some(vec![stone])));
        assert!(opens(&[&[47, 0, 7][..], b"\x0a\0\0\0Atlas.Show"].concat()) && !opens(b"Atlas"));
    }
}
