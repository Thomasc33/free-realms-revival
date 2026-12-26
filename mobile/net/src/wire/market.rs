//! The Station Cash shop: what the server sells for the play currency that it gives for playing.
//! Layouts are those of `osfr_tools::station_cash`, whose writers are private to the server.
use super::{Op, Reader, Writer};
use osfr_tools::{
    npc_interaction::decode_merchant_list_66_42,
    station_cash::{ORDER_INSUFFICIENT_SC, ORDER_SUCCESS},
};
use std::collections::HashMap;

pub const STORE: Op = Op::Kind(66, 5);
pub const GROUPS: Op = Op::Kind(66, 6);
pub const SHELVES: Op = Op::Kind(66, 7);
pub const BALANCE: Op = Op::Kind(66, 11);
pub const OWNED: Op = Op::Kind(66, 39);
pub const ORDERED: Op = Op::Kind(66, 4);
/// A ride or a pet that stands in the world for sale was clicked.
pub const DISPLAY: Op = Op::Kind(66, 42);

/// (R) Far more than the shipped store's bundles.
const MAX_BUNDLES: u32 = 65_536;
const MAX_SHELVES: u32 = 4_096;

/// Something for sale: one item, or a pack of several.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bundle {
    pub id: u32,
    pub store: u32,
    /// Ids for [`crate::text`].
    pub name: i32,
    pub description: i32,
    /// An image set.
    pub icon: i32,
    pub price: u32,
    /// The [`Shelf::group`] it lies on.
    pub group: u32,
    pub new: bool,
    /// The items in it and how many of each.
    pub items: Vec<(i32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shelf {
    pub id: u32,
    pub name: i32,
    /// The shelf it is a part of, or 0.
    pub parent: u32,
    pub order: u32,
}

/// The body of a message of this kind.
fn body(op: Op, message: &[u8]) -> Option<Reader<'_>> {
    op.matches(message).then(|| Reader(&message[4..]))
}

fn rows<T>(r: &mut Reader, most: u32, row: impl Fn(&mut Reader) -> Option<T>) -> Option<Vec<T>> {
    let count = r.u32().filter(|count| *count <= most)?;
    (0..count).map(|_| row(r)).collect()
}

/// `station_cash::store_packet`; client `00b3da50`, `00b3fa00`, `00b41860`.
pub fn store(message: &[u8]) -> Option<Vec<Bundle>> {
    let mut r = body(STORE, message)?;
    r.skip(20)?;
    (r.word()?, r.word()?);
    rows(&mut r, MAX_BUNDLES, |r| {
        r.skip(4)?;
        let (id, name, description) = (r.u32()?, r.i32()?, r.i32()?);
        r.skip(4)?;
        let icon = r.word()?.parse().unwrap_or(0);
        r.word()?;
        r.skip(1)?;
        r.word()?;
        r.skip(4)?;
        let price = r.u32()?;
        r.skip(12 + 16 + 4 + 1 + 16)?;
        let items = rows(r, MAX_SHELVES, |r| {
            let count = r.u32()?;
            r.skip(4)?;
            let item = r.i32()?;
            r.word()?;
            Some((item, count))
        })?;
        let (store, group) = (r.u32()?, r.u32()?);
        r.skip(1 + 32 + 1)?;
        let new = r.take(1)?[0] != 0;
        r.skip(1 + 31)?;
        Some(Bundle { id, store, name, description, icon, price, group, new, items })
    })
}

/// `station_cash::category_tree_packet`.
pub fn shelves(message: &[u8]) -> Option<Vec<Shelf>> {
    rows(&mut body(SHELVES, message)?, MAX_SHELVES, |r| {
        r.skip(4)?;
        let (id, name) = (r.u32()?, r.i32()?);
        (r.word()?, r.word()?);
        let parent = r.u32()?;
        r.skip(4)?;
        Some(Shelf { id, name, parent, order: r.u32()? })
    })
}

/// Which shelf a [`Bundle::group`] means (`station_cash::category_groups_packet`).
pub fn groups(message: &[u8]) -> Option<HashMap<u32, u32>> {
    let row = |r: &mut Reader| {
        r.skip(4)?;
        Some((r.u32()?, rows(r, MAX_SHELVES, |r| r.u32())?))
    };
    let all = rows(&mut body(GROUPS, message)?, MAX_SHELVES, row)?;
    Some(all.into_iter().filter_map(|(group, shelves)| Some((group, *shelves.first()?))).collect())
}

/// How much Station Cash the player has.
pub fn balance(message: &[u8]) -> Option<u32> {
    let mut r = body(BALANCE, message)?;
    r.skip(5)?;
    r.u32()
}

/// The bundles that the player has already and cannot buy twice (`requirements_packet`).
pub fn owned(message: &[u8]) -> Option<Vec<u32>> {
    let all = rows(&mut body(OWNED, message)?, MAX_BUNDLES, |r| Some((r.u32()?, r.take(1)?[0] == 0)))?;
    Some(all.into_iter().filter(|(_, owned)| *owned).map(|(id, _)| id).collect())
}

/// The bundles of a [`DISPLAY`], and the actor that shows them.
pub fn display(message: &[u8]) -> Option<(u64, Vec<u32>)> {
    let list = decode_merchant_list_66_42(message).ok()?.group;
    let guid = u64::from(list.fields[3]) | u64::from(list.fields[4]) << 32;
    Some((guid, list.entries.iter().map(|row| row.item_id).collect()))
}

/// The answer to [`order`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ordered {
    /// The number the order was given.
    pub order: u32,
    pub paid: u32,
    /// Nothing when it went through, else why not.
    pub refusal: Option<String>,
}

pub fn ordered(message: &[u8]) -> Option<Ordered> {
    let mut r = body(ORDERED, message)?;
    let (order, result, words) = (r.u32()?, r.u32()?, r.word()?);
    r.skip(4)?;
    let refusal = match result {
        ORDER_SUCCESS => None,
        ORDER_INSUFFICIENT_SC => Some("You do not have enough Station Cash.".into()),
        // The server's reason, or only the order's number.
        _ if words.contains(' ') => Some(words),
        _ => Some("The shop could not do that.".into()),
    };
    Some(Ordered { order, paid: r.u32()?, refusal })
}

/// Ask for the balance and everything that is for sale.
pub fn ask() -> Vec<u8> {
    Writer::new(66, 10).done()
}

/// Ask which bundles the player has already.
pub fn ask_owned() -> Vec<u8> {
    Writer::new(66, 38).done()
}

/// Ask what the items of a bundle are; the item table takes the answer (35/37).
pub fn describe(bundle: &Bundle) -> Vec<u8> {
    Writer::new(66, 27).u32(1).u32(bundle.store).u32(bundle.id).u32(0).done()
}

/// Buy one bundle for Station Cash, in its own colour. The number must be new for this character,
/// for ever: the server takes a number it has seen for the same order come twice.
pub fn order(bundle: &Bundle, number: u32) -> Vec<u8> {
    let w = Writer::new(66, 3).text("").text("").u32(number).text("").text("").text("").text("");
    w.u32(1).u32(bundle.id).u32(bundle.store).u32(1).text("").text("").done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::station_cash;

    #[test]
    fn a_store_is_read_whole_or_not_at_all() {
        let bundle = |id: u32, new: u8| {
            let w = Writer::default().u32(id).u32(id).i32(70).i32(71).u32(1).text("900").text("").u8(0).text("");
            let w = w.u32(4).u32(250).bytes(&[0; 49]).u32(1).u32(2).i32(5000).i32(5000).text("");
            w.u32(9).u32(3).u8(0).bytes(&[0; 32]).bytes(&[0, new, 0]).bytes(&[0; 31]).done()
        };
        let head = Writer::new(66, 5).u32(1).u32(9).u32(9).i32(1).i32(1).text("").text("").u32(2);
        let message = head.bytes(&bundle(6, 0)).bytes(&bundle(7, 1)).done();
        let goods = store(&message).unwrap();
        let first = Bundle { id: 6, store: 9, name: 70, description: 71, icon: 900, price: 250, group: 3, new: false, items: vec![(5000, 2)] };
        assert_eq!(goods, [first.clone(), Bundle { id: 7, new: true, ..first.clone() }]);

        let tree = Writer::new(66, 7).u32(1).u32(3).u32(3).i32(80).text("").text("").u32(2).u32(5).u32(1).u8(1).done();
        assert_eq!(shelves(&tree).unwrap(), [Shelf { id: 3, name: 80, parent: 2, order: 1 }]);
        let map = Writer::new(66, 6).u32(1).u32(3).u32(3).u32(1).u32(8).done();
        assert_eq!(groups(&map).unwrap(), HashMap::from([(3, 8)]));
        let mine = Writer::new(66, 39).u32(2).u32(6).u8(0).u32(7).u8(1).done();
        assert_eq!(owned(&mine).unwrap(), [6]);
        assert_eq!(balance(&station_cash::wallet_packet(50)), Some(50));
        let no = Writer::new(66, 4).u32(3).u32(2).text("Sold out today.").u32(0).u32(0).done();
        assert_eq!(ordered(&no).unwrap().refusal.as_deref(), Some("Sold out today."));

        for message in [&message, &tree, &map, &mine, &no] {
            for end in 0..message.len() {
                let cut = &message[..end];
                let all = message[2] == 7 && end == message.len() - 1;
                let read = store(cut).is_some() || shelves(cut).is_some() || groups(cut).is_some() || owned(cut).is_some();
                assert!((!read && ordered(cut).is_none()) || all, "{:?} {end}", &message[..4]);
            }
            for at in 4..message.len() - 4 {
                let mut bad = message.to_vec();
                bad[at..at + 4].fill(0xff);
                (store(&bad), shelves(&bad), groups(&bad), owned(&bad), ordered(&bad), balance(&bad), display(&bad));
            }
        }

        // The server reads the requests as they are meant.
        let read = station_cash::decode_order(&order(&first, 77), false).unwrap();
        let detail = station_cash::OrderDetail { bundle_id: 6, store_id: 9, quantity: 1, tint: 0 };
        assert_eq!((read.tracking_id, read.details, read.coupon, read.gift), (77, vec![detail], false, false));
        let asked = station_cash::decode_content_request(&describe(&first)).unwrap();
        assert_eq!((asked.len(), asked[0].store_id, asked[0].bundle_id), (1, 9, 6));
    }
}
