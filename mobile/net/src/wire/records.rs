//! What a player has gathered: collections (in the self data and 38/8 to 38/11), achievements (150),
//! titles (152) and gifts that wait to be claimed (108). Layouts: `osfr_tools::progression_extras`,
//! which cites the client's readers.
use super::{
    Op, Reader, Writer,
    reward::{Prize, Reward, bundle},
};
use osfr_tools::{
    progression_extras::{self, ClaimItem, ClaimItemEntry},
    startup_selfdata::{CollectionRecord, RewardBundle, SelfData},
};

pub const COLLECTIONS: [Op; 4] = [Op::Kind(38, 8), Op::Kind(38, 9), Op::Kind(38, 10), Op::Kind(38, 11)];
pub const ACHIEVEMENTS: Op = Op::Family(150);
pub const TITLES: Op = Op::Family(152);
pub const GIFTS: Op = Op::Family(108);

/// Rows of a list that are read.
const MOST: u32 = 4096;

/// A thing of a collection. `icon` is an image set, `name` a text id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Piece {
    pub id: i32,
    pub icon: i32,
    pub name: i32,
    pub index: i32,
    pub found: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collection {
    pub id: i32,
    pub name: i32,
    pub about: i32,
    /// A row of `CollectionCategories.txt`.
    pub category: i32,
    pub icon: i32,
    pub reward: Reward,
    pub pieces: Vec<Piece>,
}

impl Collection {
    pub fn found(&self) -> usize {
        self.pieces.iter().filter(|piece| piece.found).count()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Started(Collection),
    Removed(i32),
    /// A piece of a collection, new or found.
    Piece(i32, Piece),
    PieceGone(i32, i32),
}

/// Seven words and a flag (38/10, `008d8570`): the piece, and the collection it belongs to.
fn piece(r: &mut Reader) -> Option<(i32, Piece)> {
    let (id, icon, _tint, name) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let (collection, index, _) = (r.i32()?, r.i32()?, r.i32()?);
    let found = r.take(1)?[0] != 0;
    Some((collection, Piece { id, icon, name, index, found }))
}

/// The same in the list of a collection (`008dacc0`), which has another order.
fn listed(r: &mut Reader) -> Option<Piece> {
    let (id, index, _collection, name) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let (icon, _tint, _) = (r.i32()?, r.i32()?, r.i32()?);
    Some(Piece { id, icon, name, index, found: r.take(1)?[0] != 0 })
}

fn collection(r: &mut Reader) -> Option<Collection> {
    let (id, name, about, category, icon) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    r.skip(8)?;
    let reward = bundle(r)?;
    let count = r.u32().filter(|count| *count <= MOST)?;
    let pieces = (0..count).map(|_| r.skip(4).and_then(|()| listed(r))).collect::<Option<_>>()?;
    Some(Collection { id, name, about, category, icon, reward, pieces })
}

/// A bundle that the server's reader has taken apart already.
fn reward(of: &RewardBundle) -> Option<Reward> {
    let word = |at: usize| Some(i32::from_le_bytes(of.fixed_fields.get(at..at + 4)?.try_into().ok()?));
    let prizes = of.entries.iter().filter(|entry| entry.hidden == 0).filter_map(|entry| {
        let mut r = Reader(&entry.common_fields);
        let (icon, _tint, name, count, item) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.i32()?);
        Some(Prize { icon, name, count, item })
    });
    Some(Reward { coins: word(0)?, stars: word(4)?, icon: word(52)?, name: word(56)?, prizes: prizes.collect() })
}

pub fn own_collections(own: &SelfData) -> Vec<Collection> {
    let one = |record: &CollectionRecord| {
        let [id, name, about, category, icon, ..] = record.prefix.map(|word| word as i32);
        let pieces = record.keyed_rows.iter().filter_map(|row| listed(&mut Reader(&row.payload))).collect();
        Some(Collection { id, name, about, category, icon, reward: reward(&record.reward)?, pieces })
    };
    own.collections.iter().filter_map(one).collect()
}

pub fn change(message: &[u8]) -> Option<Change> {
    COLLECTIONS.iter().any(|op| op.matches(message)).then_some(())?;
    let mut r = Reader(message.get(4..)?);
    Some(match message[2] {
        8 => {
            r.skip(4)?;
            Change::Started(collection(&mut r)?)
        }
        9 => Change::Removed(r.i32()?),
        10 => {
            let (collection, piece) = piece(&mut r)?;
            Change::Piece(collection, piece)
        }
        _ => Change::PieceGone(r.i32()?, r.i32()?),
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Achievement {
    pub id: i32,
    pub name: i32,
    pub about: i32,
    pub done: bool,
    pub count: i32,
    pub required: i32,
    pub icon: i32,
    /// A row of `AchievementCategories.txt`.
    pub category: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Feat {
    All(Vec<Achievement>),
    Done(i32),
    Progress { id: i32, count: i32 },
}

fn achievement(r: &mut Reader) -> Option<Achievement> {
    let (id, name, about) = (r.i32()?, r.i32()?, r.i32()?);
    r.skip(1 + 8)?;
    let finished = r.u64()?;
    r.skip(4)?;
    bundle(r)?;
    let goals = r.u32().filter(|count| *count <= 64)?;
    let (mut count, mut required) = (0, 0);
    for goal in 0..goals {
        r.skip(16 + 1)?;
        bundle(r)?;
        r.skip(4)?;
        let (now, all) = (r.i32()?, r.i32()?);
        r.skip(4 + 1 + 4)?;
        if goal == 0 {
            (count, required) = (now, all);
        }
    }
    let icon = r.i32()?;
    r.skip(12 + 1)?;
    Some(Achievement { id, name, about, done: finished != 0, count, required, icon, category: r.i32()? })
}

pub fn feat(message: &[u8]) -> Option<Feat> {
    let mut r = Reader(message.get(2..).filter(|_| ACHIEVEMENTS.matches(message))?);
    Some(match r.u32()? {
        3 => Feat::Done(r.i32()?),
        4 => {
            let count = r.u32().filter(|count| *count <= MOST)?;
            Feat::All((0..count).map(|_| achievement(&mut r)).collect::<Option<_>>()?)
        }
        7 => {
            let id = r.i32()?;
            r.skip(4)?;
            Feat::Progress { id, count: r.i32()? }
        }
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Title {
    pub id: i32,
    pub name: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TitleNews {
    All(Vec<Title>, i32),
    New(Title),
    Gone(i32),
}

pub fn titles(message: &[u8]) -> Option<TitleNews> {
    let mut r = Reader(message.get(2..).filter(|_| TITLES.matches(message))?);
    fn title(r: &mut Reader) -> Option<Title> {
        let (id, _kind, name, _picture) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
        Some(Title { id, name })
    }
    Some(match r.u32()? {
        1 => TitleNews::New(title(&mut r)?),
        2 => TitleNews::Gone(r.i32()?),
        3 => {
            r.skip(4)?;
            let count = r.u32().filter(|count| *count <= MOST)?;
            let all = (0..count).map(|_| title(&mut r)).collect::<Option<_>>()?;
            TitleNews::All(all, r.i32()?)
        }
        _ => return None,
    })
}

/// Wear a title; 0 for none.
pub fn wear_title(id: i32) -> Vec<u8> {
    Writer::family(152).u32(4).i32(id).done()
}

/// Ask for the titles.
pub fn ask_titles() -> Vec<u8> {
    Writer::family(152).u32(5).done()
}

/// Something that waits to be claimed: its numbers, and the items (definition, count).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gift {
    pub ids: Vec<u64>,
    pub name: i32,
    pub icon: i32,
    pub items: Vec<(i32, i32)>,
}

/// The gifts that wait, and whether a claim was refused.
pub fn gifts(message: &[u8]) -> Option<(Vec<Gift>, bool)> {
    let mut r = Reader(message.get(4..).filter(|_| GIFTS.matches(message))?);
    let refused = match message[2] {
        2 => {
            r.skip(1)?;
            false
        }
        4 => {
            r.skip(4)?;
            r.take(1)?[0] == 0
        }
        _ => return None,
    };
    let count = r.u32().filter(|count| *count <= MOST)?;
    let mut at = 0;
    let gift = |_| {
        let item = ClaimItem::decode(r.0, &mut at).ok()?;
        // Gifts of the account have their number in the last word and a tint in the first, those of the
        // character the number in the first.
        let count = |entry: &ClaimItemEntry| entry.field_4.max(entry.field_14).clamp(1, i32::MAX as u32) as i32;
        let items = item.entries.iter().map(|entry| (entry.item_id as i32, count(entry))).collect();
        Some(Gift { ids: item.claim_ids, name: item.name_id as i32, icon: item.icon[0] as i32, items })
    };
    Some(((0..count).map(gift).collect::<Option<_>>()?, refused))
}

pub fn ask_gifts() -> Vec<u8> {
    Writer::new(108, 1).done()
}

/// Take a gift. The number of the request may be used once.
pub fn claim(request: u32, gift: &Gift) -> Option<Vec<u8>> {
    progression_extras::claim_request(request, &gift.ids).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(w: Writer) -> Writer {
        w.bytes(&[0; 69])
    }

    #[test]
    fn records_are_read_and_a_cut_one_is_refused() {
        let one = |w: Writer| {
            let w = bundle(w.i32(5).i32(50).i32(51).u8(0).u64(9).u64(9).f32(1.0)).u32(1);
            let w = bundle(w.u32(1).u32(1).i32(50).i32(51).u8(0)).u32(2).i32(3).i32(4).u32(0).u8(0).u32(0);
            w.i32(77).u32(0).u32(1).u32(0).u8(1).i32(6)
        };
        let all = one(one(Writer::family(150).u32(4).u32(2))).done();
        let Some(Feat::All(list)) = feat(&all) else { panic!("not read") };
        let wanted = Achievement { id: 5, name: 50, about: 51, done: true, count: 3, required: 4, icon: 77, category: 6 };
        assert_eq!(list, [wanted.clone(), wanted]);
        assert!((1..all.len()).all(|end| feat(&all[..end]).is_none()));

        let words = |w: Writer| [41, 7, 0, 8, 10, 1, 0].into_iter().fold(w, Writer::i32).u8(1);
        let piece = Piece { id: 41, icon: 7, name: 8, index: 1, found: true };
        assert_eq!(change(&words(Writer::new(38, 10)).done()), Some(Change::Piece(10, piece)));
        let record = bundle([10, 1, 2, 3, 4, 0, 1].into_iter().fold(Writer::new(38, 8).u32(0), Writer::i32));
        let row = [41, 1, 10, 8, 7, 0, 0].into_iter().fold(record.u32(1).u32(41), Writer::i32).u8(1);
        let Some(Change::Started(started)) = change(&row.done()) else { panic!("not read") };
        assert_eq!((started.id, started.category, started.pieces), (10, 3, vec![piece]));

        // The server's own messages: a title is its number, its type, its name and its picture.
        let mut state = progression_extras::TitleState::default();
        let title = Title { id: 8, name: 900 };
        assert_eq!(titles(&state.add([8, 2, 900, 77]).unwrap()), Some(TitleNews::New(title)));
        let all = state.handle_select_request(&wear_title(8)).unwrap();
        assert_eq!(titles(&all), Some(TitleNews::All(vec![title], 8)));
        assert_eq!(titles(&state.remove(8).unwrap()), Some(TitleNews::Gone(8)));
        let counted = |ids: u32, first: i32, last: i32| {
            let head = Writer::new(108, 2).u8(1).u32(1).u32(ids).u64(3).i32(1).i32(2).i32(4).i32(0);
            head.u32(1).i32(first).i32(66).i32(last).u64(0).done()
        };
        let gift = |ids: u32| counted(ids, 2, 0);
        assert_eq!(gifts(&counted(1, 0, 5)).unwrap().0[0].items, [(66, 5)], "one of the account");
        let Some((gifts_read, false)) = gifts(&gift(1)) else { panic!("not read") };
        assert_eq!(gifts_read, [Gift { ids: vec![3], name: 1, icon: 4, items: vec![(66, 2)] }]);
        assert_eq!((gifts(&gift(0)), gifts(&gift(9))), (None, None));
    }
}
