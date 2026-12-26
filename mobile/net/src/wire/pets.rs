//! Pets (family 53, one-byte kinds): what the player has, calling them, care, tricks, names and
//! clothes. Layouts: `osfr_tools::pets` (`append_pet_record`, `list_packet`, the packet writers at its
//! end, `PetRequest::decode`), which cite the original client.
use super::{Op, Reader, Writer};
use crate::Attachment;

const FAMILY: u16 = 53;
pub const ALL: Op = Op::Family(FAMILY);
/// Somebody puts something on or takes it off, see [`equips`].
pub const EQUIPS: Op = Op::Kind(35, 6);

/// (R) The server keeps fewer; both bounds only stop a bad count.
const MAX_PETS: u32 = 1024;
const MAX_ROWS: u32 = 1024;

/// The places of the care kit, as the server numbers them.
pub mod kit {
    pub const SHAMPOO: usize = 1;
    pub const TOY: usize = 3;
    pub const BRUSH: usize = 4;
    pub const BOWL: usize = 5;
    pub const FOOD: usize = 6;
    pub const PLACES: usize = 8;
    /// An item for a place has this much more as its slot (`UTILITY_SLOT_OFFSET`).
    pub const SLOT: i32 = 199;
}

/// Where clothes go: the slot of the item and a name to show (`WEARABLE_SLOTS`).
pub const CLOTHES: [(i32, &str); 5] = [(1, "Head"), (6, "Collar"), (3, "Body"), (5, "Feet"), (7, "Toy")];
/// Item types: clothes and throwable toys, and the rest of the care kit.
pub const WEARABLE_TYPE: i32 = 3;
pub const KIT_TYPE: i32 = 4;
pub const FAVOURITES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Needs {
    /// 0 to 100 each.
    pub food: f32,
    pub groom: f32,
    pub play: f32,
    pub mood: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trick {
    pub id: u32,
    pub icon: i32,
    /// For [`crate::text`].
    pub name: i32,
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pet {
    pub id: u32,
    pub needs: Needs,
    pub tricks: Vec<Trick>,
    /// Bag entries it wears.
    pub wears: Vec<i32>,
    /// The classes of the items made for it.
    pub classes: Vec<i32>,
    /// Empty until the player gives one; then `kind_name` is shown.
    pub name: String,
    pub kind_name: i32,
    /// A set of pictures.
    pub icon: i32,
    /// Only to look at: no needs, tricks or clothes.
    pub vanity: bool,
    pub favourites: [u32; FAVOURITES],
    /// Bag entries by [`kit`] place, 0 = none.
    pub kit: [i32; kit::PLACES],
}

/// What the server says about pets.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// All of them, and the one that is out with its actor.
    List(Vec<Pet>, Option<(u32, u64)>),
    Out(Option<(u32, u64)>),
    Needs(u32, Needs),
    Favourite { pet: u32, place: usize, trick: u32 },
    Kit { pet: u32, place: usize, item: i32 },
    /// The pet eats, until `Free`.
    Eats,
    /// Brushing may begin and lasts so many seconds.
    Grooms(u32),
    /// Whatever it did is over, or was refused.
    Free,
    /// The pet does a trick; a text id of its name.
    Trick(i32),
    /// The toy may be thrown: ask for a place.
    Aim,
    /// The answer to [`can_go`].
    CanGo(bool),
}

pub fn news(message: &[u8]) -> Option<News> {
    let mut r = Reader(message);
    if r.u16()? != FAMILY {
        return None;
    }
    Some(match byte(&mut r)? {
        3 => News::Needs(r.u32()?, needs(&mut r)?),
        5 => {
            let count = r.u32().filter(|count| *count <= MAX_PETS)?;
            let pets = (0..count).map(|_| pet(&mut r)).collect::<Option<_>>()?;
            News::List(pets, out(&mut r)?)
        }
        9 => News::Out(out(&mut r)?),
        14 => {
            let (pet, place, trick) = (r.u32()?, r.u32()? as usize, r.u32()?);
            (place < FAVOURITES).then_some(News::Favourite { pet, place, trick })?
        }
        15 => {
            r.skip(4)?;
            let kind = r.u32()?;
            r.skip(4)?;
            match kind {
                1 => News::Trick(r.i32()?),
                3 => News::Free,
                _ => return None,
            }
        }
        16 => {
            r.skip(1)?;
            let (pet, place, item) = (r.u32()?, r.u32()? as usize, r.i32()?);
            (place < kit::PLACES).then_some(News::Kit { pet, place, item })?
        }
        20 => {
            r.skip(4)?;
            match r.u32()? {
                1 => News::Eats,
                2 | 4 | 6 => News::Free,
                3 => News::Grooms(r.u32()?),
                _ => return None,
            }
        }
        26 => {
            r.skip(16)?;
            News::CanGo(byte(&mut r)? != 0)
        }
        33 => News::Aim,
        _ => return None,
    })
}

/// An actor changes what it has in the slot of this piece; without a model it takes it off
/// (`osfr_tools::inventory::equip_change_packet`).
pub fn equips(message: &[u8]) -> Option<(u64, Attachment)> {
    if !EQUIPS.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let actor = r.u64()?;
    r.skip(4)?;
    let piece = Attachment {
        model_name: r.word()?,
        texture_alias: r.word()?,
        tint_alias: r.word()?,
        tint_id: r.i32()?,
        composite_effect_id: r.i32()?,
        slot: r.i32()?,
    };
    Some((actor, piece))
}

fn byte(r: &mut Reader) -> Option<u8> {
    r.take(1).map(|byte| byte[0])
}

fn needs(r: &mut Reader) -> Option<Needs> {
    // Not `floats`: one damaged need is no reason to lose all pets.
    let mut need = || {
        let need = f32::from_bits(r.u32()?);
        Some(if need.is_finite() { need.clamp(0.0, 100.0) } else { 0.0 })
    };
    Some(Needs { food: need()?, groom: need()?, play: need()?, mood: need()? })
}

/// The pet that is out and its actor.
fn out(r: &mut Reader) -> Option<Option<(u32, u64)>> {
    let (pet, actor) = (r.u32()?, r.u64()?);
    Some((pet != 0).then_some((pet, actor)))
}

fn pet(r: &mut Reader) -> Option<Pet> {
    fn rows<T>(r: &mut Reader, mut row: impl FnMut(&mut Reader) -> Option<T>) -> Option<Vec<T>> {
        let count = r.u32().filter(|count| *count <= MAX_ROWS)?;
        (0..count).map(|_| row(r)).collect()
    }
    r.skip(4)?;
    let id = r.u32()?;
    r.skip(1 + 4)?;
    let needs = needs(r)?;
    r.skip(1)?;
    let tricks = rows(r, |r| {
        r.skip(4)?;
        let (id, icon, name) = (r.u32()?, r.i32()?, r.i32()?);
        r.skip(20)?;
        Some(Trick { id, icon, name, known: byte(r)? != 0 })
    })?;
    let wears = rows(r, |r| r.i32())?;
    let classes = rows(r, |r| {
        r.skip(4)?;
        let class = r.i32()?;
        r.skip(4)?;
        Some(class)
    })?;
    let name = r.text()?;
    let kind_name = r.i32()?;
    r.skip(4)?;
    r.text()?;
    let icon = r.i32()?;
    let vanity = byte(r)? != 0;
    r.skip(4 + 1)?;
    let mut favourites = [0; FAVOURITES];
    for trick in &mut favourites {
        *trick = r.u32()?;
    }
    let mut kit = [0; kit::PLACES];
    for item in &mut kit {
        *item = r.i32()?;
    }
    Some(Pet { id, needs, tricks, wears, classes, name, kind_name, icon, vanity, favourites, kit })
}

fn request(kind: u8) -> Writer {
    Writer::family(FAMILY).u8(kind)
}

pub fn call(pet: u32) -> Vec<u8> {
    request(4).u32(pet).u8(1).done()
}

pub fn send_away() -> Vec<u8> {
    request(4).u32(0).u8(0).done()
}

/// Name the pet that is out: a first and a second name of the client's `PetNames.txt`.
pub fn rename(name: &str) -> Vec<u8> {
    request(6).text(name).done()
}

/// Do a trick. The original client says so once it is drawn, with [`trick_drawn`] right behind.
pub fn trick(trick: u32) -> Vec<u8> {
    request(7).u32(trick).done()
}

pub fn trick_drawn(trick: u32) -> Vec<u8> {
    request(8).u32(trick).done()
}

/// Dress the pet that is out in a bag entry, or take it off.
pub fn wear(on: bool, slot: i32, item: i32) -> Vec<u8> {
    request(11).u8((!on).into()).i32(slot).i32(item).done()
}

pub fn favourite(pet: u32, place: usize, trick: u32) -> Vec<u8> {
    request(14).u32(pet).u32(place as u32).u32(trick).done()
}

/// Put a bag entry into a [`kit`] place.
pub fn fit(pet: u32, place: usize, item: i32) -> Vec<u8> {
    request(16).u8(0).u32(pet).u32(place as u32).i32(item).done()
}

pub fn groom(pet: u32) -> Vec<u8> {
    request(18).u32(pet).u32(0).done()
}

pub fn feed(pet: u32) -> Vec<u8> {
    request(19).u32(pet).u32(0).done()
}

/// A stroke of the hand, or of the brush while grooming.
pub fn stroke(brush: bool, milliseconds: u32, movement: u32) -> Vec<u8> {
    request(22).u32(if brush { 2 } else { 0 }).u32(3).u32(milliseconds).u32(movement).done()
}

/// Whether the pet waits in its place while its owner looks after it.
pub fn stay(yes: bool) -> Vec<u8> {
    request(24).u32(yes.into()).done()
}

fn point(writer: Writer, at: [f32; 3]) -> Writer {
    at.into_iter().fold(writer, Writer::f32).f32(1.0)
}

/// Whether the pet can get there. Without a toy in hand it goes, too.
pub fn can_go(at: [f32; 3]) -> Vec<u8> {
    point(request(26), at).u8(0).done()
}

/// Take out the toy; the answer is [`News::Aim`], or [`News::Free`] for no.
pub fn take_toy() -> Vec<u8> {
    request(33).u32(0).u32(0).done()
}

pub fn throw_toy(at: [f32; 3]) -> Vec<u8> {
    let place = point(request(33).u32(0).u32(2), at);
    point(point(place, at), at).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::pets::{PetRequest, PetService};

    /// As `append_pet_record` writes one with two tricks.
    fn record() -> Vec<u8> {
        let trick = |id: u32, known: u8| Writer::default().u32(id).u32(id).i32(7).i32(62).bytes(&[0; 20]).u8(known).done();
        let start = Writer::default().u32(3).u32(3).u8(1).u32(9).f32(60.0).f32(f32::NAN).f32(500.0).f32(40.0).u8(0);
        let middle = start.u32(2).bytes(&trick(11, 1)).bytes(&trick(12, 0)).u32(1).i32(55).u32(1).i32(1).i32(200).i32(0);
        let end = middle.text("Big Rex").i32(1234).u32(5).text("tan").i32(88).u8(0).u32(0).u8(0);
        (0..12).fold(end, |writer, i| writer.i32(i)).done()
    }

    #[test]
    fn pets_are_read_whole_or_not_at_all() {
        let list = Writer::family(53).u8(5).u32(1).bytes(&record()).u32(3).u64(99).done();
        let Some(News::List(pets, Some((3, 99)))) = news(&list) else { panic!("{:?}", news(&list)) };
        let pet = &pets[0];
        assert_eq!((pet.id, pet.name.as_str(), pet.icon, &pet.wears, &pet.classes), (3, "Big Rex", 88, &vec![55], &vec![200]));
        assert_eq!(pet.needs, Needs { food: 60.0, groom: 0.0, play: 100.0, mood: 40.0 });
        assert_eq!(pet.tricks[0], Trick { id: 11, icon: 7, name: 62, known: true });
        assert_eq!((pet.favourites, pet.kit), ([0, 1, 2, 3], [4, 5, 6, 7, 8, 9, 10, 11]));
        for end in 0..list.len() {
            assert_eq!(news(&list[..end]), None);
        }
        assert_eq!(news(&Writer::family(53).u8(5).u32(u32::MAX).done()), None);
        // The server's own writer, without a pet.
        let service = PetService::new(PetService::bundled_content().unwrap()).unwrap();
        assert_eq!(news(&service.list_packet()), Some(News::List(Vec::new(), None)));
        let hat = Attachment { model_name: "hat.adr".into(), tint_id: 4, slot: 1, ..Attachment::default() };
        let change = osfr_tools::inventory::equip_change_packet(99, 5, Some(&hat), 1, 0);
        assert_eq!((equips(&change), equips(&change[..30])), (Some((99, hat)), None));
        // Places that would point outside a pet.
        assert_eq!(news(&Writer::family(53).u8(14).u32(3).u32(4).u32(11).done()), None);
        assert_eq!(news(&Writer::family(53).u8(16).u8(0).u32(3).u32(8).u32(11).done()), None);
    }

    #[test]
    fn the_server_understands_the_requests() {
        let asked = |request: Vec<u8>| PetRequest::decode(&request).unwrap().unwrap();
        let at = [1.0, 2.0, 3.0];
        let position = [1.0, 2.0, 3.0, 1.0];
        assert_eq!(asked(call(3)), PetRequest::Summon { pet_id: 3 });
        assert_eq!(asked(send_away()), PetRequest::Dismiss);
        assert_eq!(asked(rename("Big Rex")), PetRequest::Rename { name: "Big Rex".into() });
        assert_eq!(asked(trick(11)), PetRequest::PerformTrick { trick_id: 11 });
        assert_eq!(asked(trick_drawn(11)), PetRequest::TrickResult { trick_id: 11 });
        assert_eq!(asked(wear(true, 6, 55)), PetRequest::Equip { clear: false, slot: 6, item: 55 });
        assert_eq!(asked(favourite(3, 1, 11)), PetRequest::Favorite { pet_id: 3, slot: 1, trick_id: 11 });
        assert_eq!(asked(fit(3, 5, 55)), PetRequest::Utility { remove: false, pet_id: 3, slot: 5, item: 55 });
        assert_eq!(asked(groom(3)), PetRequest::Groom { pet_id: 3 });
        assert_eq!(asked(feed(3)), PetRequest::Feed { pet_id: 3 });
        assert_eq!(asked(stroke(true, 300, 900)), PetRequest::Tactile { mode: 2, duration_ms: 300, movement: 900 });
        assert_eq!(asked(stay(true)), PetRequest::UiMode(1));
        assert_eq!(asked(can_go(at)), PetRequest::CanGo { position });
        assert_eq!(asked(take_toy()), PetRequest::PlayWithToy { position: None });
        assert_eq!(asked(throw_toy(at)), PetRequest::PlayWithToy { position: Some(position) });
    }
}
