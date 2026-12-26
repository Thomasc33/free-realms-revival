//! Quests: the player's log and its changes (family 49, and the list in the self data, message 12),
//! offers and endings, where the tracked goal is (47/14), and the signs over heads (35/10, 35/11).
//!
//! Layouts: `osfr_tools::{quest_engine, opening_journal, quest_journal, npc_notifications}`, which
//! cite the client's readers.
use super::{
    Op, Reader, Writer,
    reward::{Reward, bundle},
};
use osfr_tools::startup_selfdata::{self, QuestFirstRecord, SelfData};

pub const QUESTS: Op = Op::Family(49);
/// Everything about the player themselves, once on arrival.
pub const SELF: Op = Op::Family(12);
/// Everything a quest asked for is done, and somebody says so.
pub const QUEST_END: Op = Op::Kind(49, 13);
pub const PIN: Op = Op::Byte(47, 14);
pub const SIGNS: Op = Op::Kind(35, 10);
pub const NO_SIGNS: Op = Op::Kind(35, 11);
/// A quest was not offered or not accepted, because the player has as many as they may.
pub const FULL: Op = Op::Byte(47, 15);
pub const GAINED: Op = Op::Kind(38, 2);
/// The number of something in the bag has changed.
pub const COUNTED: Op = Op::Kind(38, 3);

/// The most goals of a quest and signs of a message that are read.
const MOST: u32 = 256;

/// Something a quest asks for. `name` and `about` are text ids.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Goal {
    pub id: i32,
    pub name: i32,
    pub about: i32,
    pub count: i32,
    pub required: i32,
}

impl Goal {
    pub fn done(&self) -> bool {
        self.count >= self.required.max(1)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quest {
    pub id: i32,
    pub name: i32,
    pub about: i32,
    pub goals: Vec<Goal>,
}

/// The log on arrival.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    pub quests: Vec<Quest>,
    /// How many quests are finished.
    pub finished: i32,
    pub tracked: Option<i32>,
}

/// A quest to accept or not. The number stays open until `talk::answer_quest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub quest: u32,
    pub name: i32,
    pub intro: i32,
    pub about: i32,
    pub reward: Reward,
}

/// Everything is done, and `actor` says so. [`thank`] gets the reward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    pub quest: u32,
    pub actor: u64,
    pub text: i32,
    pub reward: Reward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Offered(Offer),
    /// `again`: the player had it before and only came back. `track`: show it first.
    Added { quest: Quest, again: bool, track: bool },
    Finished(i32),
    Dropped(i32),
    Counted { quest: i32, goal: i32, count: i32 },
    GoalDone { quest: i32, goal: i32 },
    Ended(End),
}

/// Where the tracked goal is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub quest: i32,
    pub goal: i32,
    pub guid: u64,
    pub place: [f32; 3],
    pub zone: u32,
}

/// A picture over an actor and on the map. `image` is a row of `NotificationImages.txt`, 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sign {
    pub guid: u64,
    pub image: i32,
    pub name: i32,
    pub about: i32,
    /// Only for the map.
    pub flat: bool,
}

pub fn news(message: &[u8]) -> Option<News> {
    let mut r = Reader(message.get(2..).filter(|_| QUESTS.matches(message))?);
    Some(match r.u32()? {
        1 => {
            let quest = r.u32()?;
            let intro = r.i32()?;
            r.skip(4)?;
            let (name, about) = (r.i32()?, r.i32()?);
            r.skip(5)?;
            // An offer whose reward cannot be read is still an offer.
            let reward = bundle(&mut r).unwrap_or_default();
            News::Offered(Offer { quest, name, intro, about, reward })
        }
        3 => {
            let (quest, again) = record(&mut r)?;
            News::Added { quest, again, track: r.take(1)?[0] != 0 }
        }
        4 => News::Finished(r.i32()?),
        6 => News::Dropped(r.i32()?),
        9 => News::Counted { quest: r.i32()?, goal: r.i32()?, count: r.i32()? },
        10 => News::GoalDone { quest: r.i32()?, goal: r.i32()? },
        13 => {
            let (actor, quest, text) = (r.u64()?, r.u32()?, r.i32()?);
            r.skip(4)?;
            News::Ended(End { quest, actor, text, reward: bundle(&mut r).unwrap_or_default() })
        }
        _ => return None,
    })
}

/// A quest as 49/3 has it (`0093c840`), and whether the start is to be kept quiet.
fn record(r: &mut Reader) -> Option<(Quest, bool)> {
    let (id, name, about) = (r.i32()?, r.i32()?, r.i32()?);
    r.skip(4 + 1 + 8 + 4)?;
    let quiet = r.take(1)?[0] != 0;
    r.skip(4)?;
    bundle(r)?;
    let count = r.u32().filter(|count| *count <= MOST)?;
    let goals = (0..count).map(|_| {
        r.skip(4)?;
        let (id, name, about) = (r.i32()?, r.i32()?, r.i32()?);
        r.skip(1)?;
        bundle(r)?;
        r.skip(4)?;
        let (count, required) = (r.i32()?, r.i32()?);
        r.skip(4 + 1 + 4)?;
        Some(Goal { id, name, about, count, required })
    });
    let goals = goals.collect::<Option<_>>()?;
    r.skip(4 + 1 + 1)?;
    Some((Quest { id, name, about, goals }, quiet))
}

/// The player's self data, for whoever needs a part of it.
pub fn own(message: &[u8]) -> Option<SelfData> {
    if !SELF.matches(message) {
        return None;
    }
    // The server's reader wants the message as it is wrapped for the original client.
    let length = u32::try_from(message.len()).ok()?;
    let wrapped = [&[5, 0, 1][..], &length.to_le_bytes(), message].concat();
    startup_selfdata::try_parse_self(&wrapped).ok()
}

pub fn log(own: &SelfData) -> Log {
    let records = &own.quest_records;
    let word = |bytes: &[u8], at: usize| Reader(bytes.get(at..).unwrap_or_default()).i32().unwrap_or(0);
    let quest = |one: &QuestFirstRecord| Quest {
        id: word(&one.prefix, 0),
        name: word(&one.prefix, 4),
        about: word(&one.prefix, 8),
        goals: (one.objectives.iter())
            .map(|goal| Goal {
                id: word(&goal.prefix, 0),
                name: word(&goal.prefix, 4),
                about: word(&goal.prefix, 8),
                count: word(&goal.tail, 4),
                required: word(&goal.tail, 8),
            })
            .collect(),
    };
    Log {
        quests: records.first.iter().map(quest).collect(),
        finished: word(&records.first_tail, 0),
        tracked: Some(word(&records.first_tail, 4)).filter(|id| *id > 0),
    }
}

/// `Some(None)` takes the pin away.
pub fn pin(message: &[u8]) -> Option<Option<Pin>> {
    let mut r = Reader(message.get(3..).filter(|_| PIN.matches(message))?);
    if r.take(1)?[0] == 0 {
        return Some(None);
    }
    let quest = r.i32()?;
    r.skip(4)?;
    let (goal, guid) = (r.i32()?, r.u64()?);
    r.skip(4)?;
    let [x, y, z, _] = r.floats::<4>()?;
    let pin = Pin { quest, goal, guid, place: [x, y, z], zone: r.u32()? };
    Some(Some(pin).filter(|pin| pin.place.iter().all(|at| at.is_finite())))
}

pub fn signs(message: &[u8]) -> Option<Vec<Sign>> {
    let mut r = Reader(message.get(4..).filter(|_| SIGNS.matches(message))?);
    let count = r.u32().filter(|count| *count <= MOST)?;
    let sign = |_| {
        let guid = r.u64()?;
        let mut sign = Sign { guid, ..Sign::default() };
        if r.take(1)?[0] != 0 {
            r.skip(5)?;
            return Some(sign);
        }
        r.skip(8)?;
        sign.image = r.i32()?;
        r.skip(4)?;
        (sign.name, sign.about) = (r.i32()?, r.i32()?);
        sign.flat = r.take(1)?[0] != 0;
        r.skip(5)?;
        Some(sign)
    };
    (0..count).map(sign).collect()
}

/// Whose signs go away.
pub fn no_signs(message: &[u8]) -> Option<Vec<u64>> {
    let mut r = Reader(message.get(4..).filter(|_| NO_SIGNS.matches(message))?);
    let count = r.u32().filter(|count| *count <= MOST)?;
    let guid = |_| {
        let guid = r.u64()?;
        r.skip(8)?;
        Some(guid)
    };
    (0..count).map(guid).collect()
}

/// Take the reward of an [`End`] and be done with the quest.
pub fn thank(quest: u32) -> Vec<u8> {
    Writer::family(49).u32(14).u32(quest).done()
}

/// Follow this quest: the server answers with its [`Pin`].
pub fn track(quest: i32) -> Vec<u8> {
    Writer::family(47).u8(12).i32(quest).done()
}

/// Give a quest up.
pub fn drop_quest(quest: i32) -> Vec<u8> {
    Writer::new(26, 23).i32(quest).done()
}

/// Work as another job.
pub fn change_job(job: i32) -> Vec<u8> {
    Writer::new(26, 13).i32(job).done()
}

/// Wear an item from the bag, by its number there.
pub fn wear(item: i32, job: i32, slot: i32) -> Vec<u8> {
    Writer::new(42, 3).i32(item).i32(job).i32(slot).done()
}

/// A thing came into the bag: which item it is, and its number there (38/2, `Inventory::write_item`).
pub fn gained(message: &[u8]) -> Option<(i32, i32)> {
    let mut r = Reader(message.get(8..).filter(|_| GAINED.matches(message))?);
    let item = r.i32()?;
    r.skip(4)?;
    Some((item, r.i32()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::reward::Prize;
    use osfr_tools::{
        npc_notifications::{Notification, encode_add},
        opening::OpeningEngine,
        opening_journal::OpeningJournal,
        quest_engine::QuestMessage,
        quest_journal,
    };
    use std::path::Path;

    /// No shorter message is read, and none panics.
    fn whole<T>(message: &[u8], read: impl Fn(&[u8]) -> Option<T>) {
        for end in 0..message.len() {
            assert!(read(&message[..end]).is_none(), "{end} of {}", message.len());
        }
    }

    /// The opening story as the server writes it: accepted, counted and finished.
    #[test]
    fn the_log_follows_the_servers_own_messages() {
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototype/osfr-tools/data/release");
        let journal = OpeningJournal::load(&content).unwrap();
        let before = OpeningEngine::load(&content, None).unwrap().journal_entries();
        let mut taken = before.clone();
        taken[0].accepted = true;
        let added = &journal.updates(&before, &taken).unwrap()[0];
        let Some(News::Added { quest, again: false, track: true }) = news(added) else { panic!("{added:?}") };
        assert_eq!((quest.id, quest.name, quest.about, quest.goals.len()), (910001, 4419559, 4419560, 2));
        let goal = quest.goals[1];
        assert_eq!((goal.id, goal.name, goal.count, goal.required, goal.done()), (91000102, 4419602, 0, 1, false));
        whole(added, news);

        let mut one = taken.clone();
        one[0].objectives[0].count = 1;
        let said: Vec<_> = journal.updates(&taken, &one).unwrap().iter().filter_map(|m| news(m)).collect();
        let (quest, goal) = (910001, 91000101);
        assert_eq!(said, [News::Counted { quest, goal, count: 1 }, News::GoalDone { quest, goal }]);
        let mut done = one.clone();
        done[0].objectives[1].count = 1;
        (done[0].completed, done[0].rewarded) = (true, true);
        let said: Vec<_> = journal.updates(&one, &done).unwrap().iter().filter_map(|m| news(m)).collect();
        assert_eq!(said.last(), Some(&News::Finished(910001)));
        let gone = QuestMessage::QuestAbandoned { quest_id: 5 }.encode_exact().unwrap();
        assert_eq!(news(&gone), Some(News::Dropped(5)));
    }

    #[test]
    fn a_reward_is_read_whole_and_a_strange_one_does_not_hide_the_offer() {
        let words = |words: &[i32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let row = |kind: i32| [words(&[kind]), vec![0], words(&[31, 0, 77, 2, 1234, 0, 0, 0]), vec![0], words(&[9])].concat();
        let bundle = |rows: &[u8]| {
            [&[1][..], &words(&[25, 40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 4, 1]), rows, &words(&[0])].concat()
        };
        let offer = |reward: &[u8]| {
            [&[49, 0][..], &words(&[1, 501, 11, 0, 12, 13, 0]), &[0], reward, &[0; 14]].concat()
        };
        let reward = Reward {
            coins: 25,
            stars: 40,
            icon: 3,
            name: 4,
            prizes: vec![Prize { icon: 31, name: 77, count: 2, item: 1234 }],
        };
        let expected = |reward| Some(News::Offered(Offer { quest: 501, name: 12, intro: 11, about: 13, reward }));
        assert_eq!(news(&offer(&bundle(&row(1)))), expected(reward.clone()));
        assert_eq!(news(&offer(&bundle(&row(23)))), expected(Reward::default()));
        let paid = [&[50, 0, 1][..], &bundle(&row(1))].concat();
        assert_eq!(super::super::reward::paid(&paid), Some(reward));
        whole(&paid, super::super::reward::paid);
        assert_eq!(thank(5), [49, 0, 14, 0, 0, 0, 5, 0, 0, 0]);
    }

    #[test]
    fn pins_and_signs_are_the_servers() {
        let place = [1.0, 2.0, 3.0];
        let sent = quest_journal::Pin { quest_id: 7, objective_id: 8, guid: 9, zone_id: 0, position: place };
        let message = quest_journal::Pin::encode(Some(&sent));
        assert_eq!(pin(&message), Some(Some(Pin { quest: 7, goal: 8, guid: 9, place, zone: 0 })));
        whole(&message, pin);
        assert_eq!(pin(&quest_journal::Pin::encode(None)), Some(None));
        let sent = Notification { kind: 1, image_id: 2, state: 0, name_id: 5, subtext_id: 6, hide_overhead: true, enabled: true };
        let message = encode_add(&[(9, sent), (10, sent)]).unwrap();
        let sign = |guid| Sign { guid, image: 2, name: 5, about: 6, flat: true };
        assert_eq!(signs(&message), Some(vec![sign(9), sign(10)]));
        whole(&message, signs);
        assert_eq!(no_signs(&[&[35, 0, 11, 0, 1, 0, 0, 0, 4], &[0; 15][..]].concat()), Some(vec![4]));
        assert_eq!(signs(&[35, 0, 10, 0, 255, 255, 255, 255]), None);
    }
}
