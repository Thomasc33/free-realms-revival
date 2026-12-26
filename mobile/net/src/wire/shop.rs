//! Shops for coins: an NPC's stock (165/10) and the Coin Shop that is open everywhere (165/1 and
//! 165/9). Prices, worth and names are in the [`super::items::Definition`]s, which the server
//! sends before an NPC's stock.
use super::{Op, Reader, Writer};
use osfr_tools::{coin_shop, npc_interaction::decode_coin_merchant_list_165_10};

pub const STOCK: Op = Op::Kind(165, 10);
pub const RECEIPT: Op = Op::Kind(165, 6);
pub const BOUGHT_BACK: Op = Op::Kind(165, 13);
/// The Coin Shop's lists: both at login, then the changing one again whenever it is asked for.
pub const COIN_SHOP: [Op; 2] = [Op::Kind(165, 1), Op::Kind(165, 9)];

/// (R) Far more than any shop lists; the shipped lists have about 4,000 rows.
const MAX_ROWS: u32 = 65_536;
/// (R) A few pages of a list; the server answers for up to 4,096 items at once.
pub const MAX_ASKED: usize = 200;

/// Where a purchase goes: an NPC, or the Coin Shop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Merchant {
    pub guid: u64,
    context: u32,
}

/// The Coin Shop.
pub const EVERYWHERE: Merchant = Merchant { guid: 0, context: u32::MAX };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub item: i32,
    pub icon: i32,
    pub name: i32,
    pub members_only: bool,
    pub can_buy: bool,
    /// The palette it may be bought in, a group of the client's `TintGroupMappings.txt`; 0 = none.
    pub palette: u32,
}

pub fn stock(message: &[u8]) -> Option<(Merchant, Vec<Offer>)> {
    let list = decode_coin_merchant_list_165_10(message).ok()?;
    let guid = u64::from(list.fields[3]) | u64::from(list.fields[4]) << 32;
    let offers = list.entries.iter().map(|row| Offer {
        item: row.item_id as i32,
        icon: row.icon_id as i32,
        name: row.name_id as i32,
        members_only: row.members_only,
        can_buy: row.can_buy,
        palette: row.available_tint_group_id,
    });
    Some((Merchant { guid, context: list.fields[0] }, offers.collect()))
}

/// A row of the Coin Shop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub item: i32,
    pub category: u32,
    /// As in [`Offer`]. (R) The server's own palette differs for some rows; then it refuses.
    pub palette: u32,
    pub can_buy: bool,
    /// Rows that are not shown belong to some NPC's stock.
    pub shown: bool,
}

/// The Coin Shop's lists: the one that stays, when the message has it, and the one that changes.
pub fn coin_shop_lists(message: &[u8]) -> Option<(Option<Vec<Row>>, Vec<Row>)> {
    // `CoinShop::dynamic_list_update` for a row; client `00c71510`.
    fn rows(r: &mut Reader) -> Option<Vec<Row>> {
        let count = r.u32().filter(|count| *count <= MAX_ROWS)?;
        let row = |r: &mut Reader| {
            let item = r.i32()?;
            r.skip(4)?;
            let (category, palette) = (r.u32()?, r.u32()?);
            let flags = r.take(3)?;
            Some(Row { item, category, palette, can_buy: flags[0] == 0, shown: flags[2] == 0 })
        };
        (0..count).map(|_| row(r)).collect()
    }
    let both = COIN_SHOP[0].matches(message);
    if !both && !COIN_SHOP[1].matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let fixed = if both { Some(rows(&mut r)?) } else { None };
    Some((fixed, rows(&mut r)?))
}

/// The names of the item categories (44/2, `item_categories`): number, then id for [`crate::text`].
pub const CATEGORIES: Op = Op::Kind(44, 2);

pub fn categories(message: &[u8]) -> Option<Vec<(u32, i32)>> {
    if !CATEGORIES.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let count = r.u32().filter(|count| *count <= 512)?;
    let row = |r: &mut Reader| {
        r.skip(4)?;
        let row = (r.u32()?, r.i32()?);
        r.skip(13)?;
        Some(row)
    };
    (0..count).map(|_| row(&mut r)).collect()
}

/// What came of a purchase or a sale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    result: u32,
    pub sold: bool,
    pub item: i32,
    /// Names a sale for [`buy_back`].
    pub transaction: u32,
    pub count: u32,
    /// Coins for one.
    pub price: u32,
}

impl Receipt {
    /// Nothing when it went through, else why not.
    pub fn refusal(&self) -> Option<&'static str> {
        refusal(self.result, self.sold)
    }

    /// The shop lists the item, but sells it to nobody.
    pub fn never(&self) -> bool {
        !self.sold && self.result == coin_shop::RESULT_INVALID_ITEM
    }

    /// It was only the colour that the shop does not have.
    pub fn wrong_color(&self) -> bool {
        self.result == coin_shop::RESULT_INVALID_TINT
    }
}

fn refusal(result: u32, sold: bool) -> Option<&'static str> {
    Some(match result {
        coin_shop::RESULT_SUCCESS => return None,
        coin_shop::RESULT_INVALID_ITEM => "The shop does not trade in this.",
        coin_shop::RESULT_INVALID_QUANTITY => "That many cannot be traded at once.",
        coin_shop::RESULT_INVALID_MERCHANT => "This shop is closed now.",
        coin_shop::RESULT_INVALID_TINT => "That colour cannot be had.",
        coin_shop::RESULT_INSUFFICIENT_COINS => "You do not have enough coins.",
        coin_shop::RESULT_NOT_A_MEMBER => "Only members can buy this.",
        // What is left once the price is there: the item found no room (`CoinShop::buy_unlimited`).
        coin_shop::RESULT_SERVICE_UNAVAILABLE if !sold => "Your bag is full, or holds all it can of this.",
        coin_shop::RESULT_SERVICE_UNAVAILABLE => "The shop does not take this.",
        _ => "The shop could not do that.",
    })
}

pub fn receipt(message: &[u8]) -> Option<Receipt> {
    if !RECEIPT.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let result = r.u32()?;
    r.skip(4)?;
    let kind = r.u32()?;
    r.skip(8)?;
    let transaction = r.u32()?;
    r.skip(8)?;
    let item = r.i32()?;
    r.skip(4)?;
    Some(Receipt { result, sold: kind == 2, item, transaction, count: r.u32()?, price: r.u32()? })
}

/// The answer to [`buy_back`]: which sale, and why not if it failed.
pub fn bought_back(message: &[u8]) -> Option<(u32, Option<&'static str>)> {
    if !BOUGHT_BACK.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    Some((r.u32()?, refusal(r.u32()?, false)))
}

/// Buy in a colour of the [`Offer::palette`], or in the item's own with `tint` 0. Only a purchase
/// chooses a colour: neither the client nor the server has a request to dye what is already owned.
pub fn buy(from: Merchant, item: i32, tint: i32, count: u32) -> Vec<u8> {
    Writer::new(165, 4).u64(from.guid).u32(from.context).i32(item).i32(tint).u32(count).done()
}

/// Sell some of a bag entry.
pub fn sell(to: Merchant, stack: i32, count: u32) -> Vec<u8> {
    Writer::new(165, 5).u64(to.guid).i32(stack).u32(count).done()
}

/// Undo a sale, all of it, for the same coins.
pub fn buy_back(transaction: u32) -> Vec<u8> {
    Writer::new(165, 12).u32(transaction).u32(0).done()
}

/// Ask for the Coin Shop's changing list, or for an NPC's stock to become buyable.
pub fn ask_list() -> Vec<u8> {
    Writer::new(165, 8).done()
}

/// Ask what these items are, [`MAX_ASKED`] at most.
pub fn describe(items: &[i32]) -> Vec<u8> {
    let items = &items[..items.len().min(MAX_ASKED)];
    items.iter().fold(Writer::new(165, 2).i32(items.len() as i32), |w, item| w.i32(*item)).done()
}
