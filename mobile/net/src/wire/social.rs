//! Other players: chat channels (15/1), friends (74 and 26/14 to 26/30), ignoring (112), groups (40),
//! guilds (129), looking at somebody (149), trading (59) and reports (68, ours: `player_reports.rs` of the server).
//!
//! [`news`] reads what the server says and gives `None` for bytes that do not fit; the functions
//! below it make the requests. Layouts: `osfr_tools::{social_chat, social_lists, guilds, player_radial,
//! trade}`, whose writers are private and named where they are read here.
use super::{Op, Reader, Writer};
use osfr_tools::{name_filter::star, social_chat::{self, NameData, PacketChat}};

pub use osfr_tools::social_chat::ChatChannel as Channel;

pub const OPS: &[Op] = &[
    Op::Kind(15, 1),
    Op::Family(22),
    Op::Kind(26, 16),
    Op::Family(40),
    Op::Family(59),
    Op::Kind(68, 101),
    Op::Kind(68, 103),
    Op::Family(74),
    Op::Family(112),
    Op::Family(129),
    Op::Family(149),
];

/// (R) The most rows of any list here; the server's own limits are lower.
const MOST: u32 = 4096;
/// The longest line the server takes, in bytes.
pub const LINE_BYTES: usize = social_chat::MAX_MESSAGE_BYTES;
/// Seconds between both locks of a trade and the first accept the server takes.
pub const TRADE_WAIT_S: f32 = 10.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Name {
    pub first: String,
    pub last: String,
}

impl Name {
    /// The two halves of a name as it is shown.
    pub fn split(shown: &str) -> Self {
        let (first, last) = shown.trim().split_once(' ').unwrap_or((shown.trim(), ""));
        Self { first: first.into(), last: last.trim().into() }
    }

    /// As it is: to ask the server for this player.
    pub fn whole(&self) -> String {
        format!("{} {}", self.first.trim(), self.last.trim()).trim().into()
    }

    /// For the screen: an older server lets any name in.
    pub fn shown(&self) -> String {
        star(&self.whole())
    }

    fn data(&self) -> NameData {
        NameData::new(self.first.as_str(), self.last.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub guid: u64,
    pub name: Name,
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mate {
    pub guid: u64,
    pub name: Name,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInvite {
    pub from: Name,
    pub guid: u64,
    /// What the answer repeats.
    record: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    Leader = 1,
    Officer = 2,
    Member = 3,
    Recruit = 4,
}

impl Rank {
    fn read(value: u32) -> Option<Self> {
        [Self::Leader, Self::Officer, Self::Member, Self::Recruit].into_iter().find(|rank| *rank as u32 == value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildMember {
    pub guid: u64,
    pub name: Name,
    pub rank: Rank,
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guild {
    pub guid: u64,
    pub name: String,
    pub motto: String,
    pub members: Vec<GuildMember>,
}

/// Why a guild's member row came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberNews {
    Joined,
    Removed,
    Left,
    Promoted,
    Demoted,
    Presence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuildNews {
    MayCreate(bool),
    Full(Guild),
    Member { guild: u64, member: GuildMember, news: MemberNews },
    Invite { guild: u64, name: String, from: Name, guid: u64 },
    Accepted(Name),
    Declined(Name),
    Motto { guild: u64, text: String },
    Renamed { guild: u64, name: String },
    Disbanded { guild: u64, name: String },
    /// The client's own name for the problem, such as `GuildNameAlreadyExists`.
    Refused(String),
    /// A player is in this guild now, or in none.
    Belongs { player: u64, guild: Option<u64> },
}

/// What a stranger may see of a player: jobs with their ranks, and the job they do now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub guid: u64,
    pub jobs: Vec<(i32, i32)>,
    pub job: i32,
    /// How many things they wear.
    pub worn: u32,
}

/// Why somebody is reported: the number on the wire, and how a player says it.
pub const REASONS: [(u8, &str); 6] = [
    (1, "Rude words"),
    (2, "Bullying"),
    (3, "Asks private things"),
    (4, "Cheating or a scam"),
    (5, "A rude name"),
    (6, "Something else"),
];
/// The longest words with a report, in characters, as in the chat. The server takes 500.
pub const REPORT_WORDS: usize = 200;

/// What became of a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reported {
    Taken,
    TooMany,
    Yourself,
    /// The player is not here, and the server remembers nothing they wrote to this one.
    Unknown,
    /// Anything else: it is not kept.
    Failed,
}

/// A thing on the table of a trade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub item: i32,
    pub definition: i32,
    pub tint: i32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TradeNews {
    Invite { from: Name, guid: u64 },
    Start { with: Name, guid: u64 },
    End,
    Coins { counter: u32, mine: bool, coins: u32 },
    Item { counter: u32, mine: bool, offer: Offer },
    /// The whole amount now on the table; 0 took it off.
    Count { counter: u32, mine: bool, item: i32, count: u32 },
    /// The other player's lock; also both, when they are taken away.
    Lock(bool),
    BothLocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A line in a channel other than the talk around the player, which is `Event::Chat`.
    Line { channel: Channel, from: u64, name: String, to: String, text: String },
    /// Nobody of this name is there to be written to.
    Away(String),
    Friends(Vec<Friend>),
    FriendAdded(Friend),
    FriendRemoved(u64),
    FriendOnline(u64),
    FriendOffline(u64),
    /// `FriendResultCode`: 1 accepted, 2 declined, 3 no answer, 5 sent, 6 away, 8 asked already.
    FriendResult { code: u8, name: Name },
    FriendAsks { guid: u64, name: Name },
    Ignored(Vec<(u64, String)>),
    IgnoreAdded(u64, String),
    IgnoreRemoved(u64),
    GroupAsks(GroupInvite),
    /// The group now; its first member leads it (R). Empty or alone: no group.
    Group(Vec<Mate>),
    GroupLeft(Mate),
    GroupRemoved(Mate),
    GroupAnswer { name: Name, yes: bool },
    /// What became of an invitation, an answer or a removal: the packet's kind, then the code.
    GroupResult { kind: u16, code: u32 },
    Guild(GuildNews),
    Look(Look),
    /// The server keeps reports for its owner. One that does not never says so.
    TakesReports,
    Reported { number: u32, answer: Reported },
    /// `session` names the trade; it is 0 where the packet has none.
    Trade { session: u32, news: TradeNews },
    /// `TradeStatus`.
    TradeStatus(u8),
    TradeRefused(Name),
}

fn name(r: &mut Reader) -> Option<Name> {
    r.skip(12)?;
    Some(Name { first: r.text()?, last: r.text()? })
}

fn u8(r: &mut Reader) -> Option<u8> {
    r.take(1).map(|byte| byte[0])
}

fn rows<T>(r: &mut Reader, mut row: impl FnMut(&mut Reader) -> Option<T>) -> Option<Vec<T>> {
    let count = r.u32().filter(|count| *count <= MOST)?;
    (0..count).map(|_| row(r)).collect()
}

pub fn news(packet: &[u8]) -> Option<News> {
    let mut r = Reader(packet);
    let r = &mut r;
    Some(match r.u16()? {
        15 if r.u16()? == 1 => {
            let line = social_chat::decode_packet_chat(packet).ok()?;
            let shown = |name: &NameData| format!("{} {}", name.first, name.last).trim().to_owned();
            News::Line {
                channel: line.channel,
                from: line.sender_guid,
                name: shown(&line.sender_name),
                to: shown(&line.target_name),
                text: line.message,
            }
        }
        22 => News::Away(r.text()?),
        26 if r.u16()? == 16 => News::FriendAsks { guid: r.u64()?, name: name(r)? },
        40 => group(r, packet)?,
        59 => trade(r)?,
        68 => match r.u16()? {
            101 => News::TakesReports,
            103 => {
                let number = r.u32()?;
                r.u64()?; // whom it was about
                let answer = match u8(r)? {
                    0 => Reported::Taken,
                    1 => Reported::TooMany,
                    2 => Reported::Yourself,
                    3 => Reported::Unknown,
                    _ => Reported::Failed,
                };
                News::Reported { number, answer }
            }
            _ => return None,
        },
        74 => match u8(r)? {
            1 => News::Friends(friends(r, |r, numbers| rows(r, |r| friend(r, numbers)))?),
            2 => {
                r.text()?;
                News::FriendOnline(r.u64()?)
            }
            3 => News::FriendOffline(r.u64()?),
            6 => News::FriendAdded(friends(r, friend)?),
            7 => News::FriendRemoved(r.u64()?),
            8 => {
                let code = u8(r)?;
                r.u64()?;
                News::FriendResult { code, name: name(r)? }
            }
            _ => return None,
        },
        112 => {
            let who = |r: &mut Reader| Some((r.u64()?, r.text()?));
            match u8(r)? {
                1 => News::Ignored(rows(r, who)?),
                2 => who(r).map(|(guid, name)| News::IgnoreAdded(guid, name))?,
                3 => News::IgnoreRemoved(r.u64()?),
                _ => return None,
            }
        }
        129 => News::Guild(guild(r)?),
        149 if u8(r)? == 1 => {
            let guid = r.u64()?;
            r.skip(1 + 4)?;
            let jobs = rows(r, |r| Some((r.i32()?, r.i32()?)))?;
            News::Look(Look { guid, jobs, job: r.i32()?, worn: r.u32()? })
        }
        _ => return None,
    })
}

/// A friend who is online has eight numbers, as the PC client reads them (`00c7f460`). Servers up to
/// 0.5.1 write seven, so what does not come out exactly with eight is read with seven.
fn friends<T>(r: &mut Reader, read: impl Fn(&mut Reader, usize) -> Option<T>) -> Option<T> {
    [8, 7].into_iter().find_map(|numbers| {
        let mut rest = Reader(r.0);
        let whole = read(&mut rest, numbers).filter(|_| rest.0.is_empty())?;
        *r = rest;
        Some(whole)
    })
}

/// `encode_friend_row`, with this many numbers.
fn friend(r: &mut Reader, numbers: usize) -> Option<Friend> {
    let (name, guid) = (name(r)?, r.u64()?);
    let online = u8(r)? != 0;
    if online {
        // In an encounter: without the place.
        let busy = u8(r)? != 0;
        r.skip(numbers * 4 + if busy { 0 } else { 8 } + 4 + 1)?;
    } else {
        r.skip(8)?;
    }
    r.skip(1)?;
    Some(Friend { guid, name, online })
}

/// `GroupMemberRecord::encode`, `encode_group_invite` and what follows them.
fn group(r: &mut Reader, packet: &[u8]) -> Option<News> {
    let mate = |r: &mut Reader| Some(Mate { guid: r.u64()?, name: name(r)? });
    let kind = r.u16()?;
    Some(match kind {
        1 => {
            let from = mate(r)?;
            mate(r)?;
            r.skip(4)?;
            let record = packet.get(4..packet.len() - r.0.len())?.to_vec();
            r.skip(5 * 4)?;
            News::GroupAsks(GroupInvite { from: from.name, guid: from.guid, record })
        }
        2 | 5 | 7 => News::GroupResult { kind, code: r.u32()? },
        3 => News::GroupLeft(mate(r)?),
        4 => {
            mate(r)?;
            let who = mate(r)?;
            r.skip(4)?;
            News::GroupAnswer { name: who.name, yes: u8(r)? != 0 }
        }
        6 => News::GroupRemoved(mate(r)?),
        // The whole list; it also follows every 40/9, which tells of one member and is not read here.
        8 => {
            // Servers up to v0.5.1 wrote a zero before the count (`encode_group_update`).
            if r.0.len() > 4 && r.0[..4] == [0; 4] {
                r.skip(4)?;
            }
            News::Group(rows(r, |r| {
                let one = mate(r)?;
                r.skip(7 * 4 + 2 + 4)?;
                Some(one)
            })?)
        }
        _ => return None,
    })
}

/// `full_data_message`, `member_status_message` and their neighbours.
fn guild(r: &mut Reader) -> Option<GuildNews> {
    Some(match r.u16()? {
        11 => GuildNews::Motto { guild: r.u64()?, text: star(&r.text()?) },
        17 => {
            let (guild, guid, name) = (r.u64()?, r.u64()?, name(r)?);
            let (rank, online) = (Rank::read(r.u32()?)?, u8(r)? != 0);
            let news = match r.u32()? {
                1 => MemberNews::Joined,
                2 => MemberNews::Removed,
                3 => MemberNews::Left,
                4 => MemberNews::Promoted,
                5 => MemberNews::Demoted,
                6 => MemberNews::Presence,
                _ => return None,
            };
            GuildNews::Member { guild, member: GuildMember { guid, name, rank, online }, news }
        }
        18 => GuildNews::Renamed { guild: r.u64()?, name: star(&r.text()?) },
        22 => {
            let guid = r.u64()?;
            r.skip(8)?;
            let (title, motto) = (star(&r.text()?), star(&r.text()?));
            r.skip(2)?;
            let members = rows(r, |r| {
                r.skip(4)?;
                let (guid, rank) = (r.u64()?, Rank::read(r.u32()?)?);
                let (name, online) = (name(r)?, u8(r)? != 0);
                r.skip(4 * 4)?;
                Some(GuildMember { guid, name, rank, online })
            })?;
            GuildNews::Full(Guild { guid, name: title, motto, members })
        }
        23 => GuildNews::Refused(r.text()?),
        24 => {
            let guid = r.u64()?;
            r.skip(8)?;
            let guild = r.u64()?;
            r.skip(4 + 8)?;
            let from = name(r)?;
            name(r)?;
            GuildNews::Invite { guild, name: star(&r.text()?), from, guid }
        }
        27 => GuildNews::Accepted(name(r)?),
        28 => GuildNews::Declined(name(r)?),
        29 => GuildNews::Disbanded { guild: r.u64()?, name: star(&r.text()?) },
        31 => {
            let (player, guild) = (r.u64()?, r.u64()?);
            GuildNews::Belongs { player, guild: (u8(r)? != 0).then_some(guild) }
        }
        32 => GuildNews::MayCreate(u8(r)? != 0),
        _ => return None,
    })
}

/// `invite_packet` to `confirm_packet` in `trade.rs`.
fn trade(r: &mut Reader) -> Option<News> {
    let kind = u8(r)?;
    let (session, news) = match kind {
        2 => {
            let (from, guid) = (name(r)?, r.u64()?);
            (r.u32()?, TradeNews::Invite { from, guid })
        }
        4 => {
            let (guid, with) = (r.u64()?, name(r)?);
            (r.u32()?, TradeNews::Start { with, guid })
        }
        15 => return Some(News::TradeStatus(u8(r)?)),
        16 => return Some(News::TradeRefused(name(r)?)),
        _ => {
            let session = r.u32()?;
            let news = match kind {
                5 => TradeNews::End,
                11..=13 => {
                    let (counter, mine) = (r.u32()?, u8(r)? != 0);
                    match kind {
                        11 => TradeNews::Coins { counter, mine, coins: r.u32()? },
                        12 => {
                            let (definition, tint, item, count) = (r.i32()?, r.i32()?, r.i32()?, r.u32()?);
                            TradeNews::Item { counter, mine, offer: Offer { item, definition, tint, count } }
                        }
                        _ => TradeNews::Count { counter, mine, item: r.i32()?, count: r.u32()? },
                    }
                }
                17 => TradeNews::Lock(u8(r)? != 0),
                18 => TradeNews::BothLocked,
                _ => return None,
            };
            (session, news)
        }
    };
    Some(News::Trade { session, news })
}

// --- requests ---

fn put_name(out: Writer, name: &Name) -> Writer {
    out.bytes(&[0; 12]).text(&name.first).text(&name.last)
}

/// A line in a channel. `to` is for [`Channel::Tell`], `guild` for [`Channel::Guild`]. `None` for a line
/// the server would refuse for its length.
pub fn say(channel: Channel, to: Option<&Name>, guild: u64, text: &str) -> Option<Vec<u8>> {
    social_chat::encode_packet_chat(&PacketChat {
        channel,
        sender_guid: 0,
        target_guid: 0,
        sender_name: NameData::default(),
        target_name: to.map(Name::data).unwrap_or_default(),
        message: text.into(),
        position: [0.0; 4],
        guild_guid: guild,
        language: 0,
        area_id: None,
    })
    .ok()
}

/// Hear a channel or not. Only the trade and the group search channel can be switched and also work.
pub fn hear(channel: Channel, on: bool) -> Option<Vec<u8>> {
    let name = match channel {
        Channel::Trade => "WorldTrade",
        Channel::LookingForGroup => "WorldLfg",
        _ => return None,
    };
    Some(Writer::new(26, if on { 32 } else { 33 }).text(name).done())
}

pub fn add_friend(shown: &str) -> Vec<u8> {
    Writer::new(26, 14).text(shown).done()
}

pub fn remove_friend(name: &Name) -> Vec<u8> {
    put_name(Writer::new(26, 15), name).done()
}

pub fn answer_friend(guid: u64, name: &Name, yes: bool) -> Vec<u8> {
    put_name(Writer::new(26, 17).u64(guid).i32((!yes).into()), name).done()
}

pub fn ignore(name: &Name, on: bool) -> Vec<u8> {
    put_name(Writer::new(26, 30), name).u8(on.into()).done()
}

pub fn invite_to_group(name: &Name) -> Vec<u8> {
    let nobody = put_name(Writer::new(40, 1).u64(0), &Name::default());
    put_name(nobody.u64(0), name).bytes(&[0; 24]).done()
}

pub fn answer_group(invite: &GroupInvite, yes: bool) -> Vec<u8> {
    Writer::new(40, 4).bytes(&invite.record).u8(yes.into()).bytes(&[0; 20]).done()
}

pub fn leave_group(me: u64) -> Vec<u8> {
    put_name(Writer::new(40, 3).u64(me), &Name::default()).done()
}

pub fn remove_from_group(mate: &Mate) -> Vec<u8> {
    put_name(Writer::new(40, 6).u64(mate.guid), &mate.name).done()
}

/// Open the player's menu on the server and pick from it. The menu itself (26/9) need not be read.
fn wheel(me: u64, other: u64, entry: i32) -> [Vec<u8>; 2] {
    [Writer::new(26, 19).u64(me).u64(other).done(), super::talk::select(other, entry)]
}

/// Ask for a player's [`Look`]; [`stop_looking`] ends it.
pub fn look_at(me: u64, other: u64) -> [Vec<u8>; 2] {
    wheel(me, other, osfr_tools::player_radial::INSPECT_ENTRY_ID)
}

pub fn stop_looking() -> Vec<u8> {
    vec![149, 0, 2]
}

/// Ask whether this server keeps reports: [`News::TakesReports`], or silence.
pub fn ask_for_reports() -> Vec<u8> {
    Writer::new(68, 100).done()
}

/// Tell the server's owner about a player. The server adds what they wrote; `reason` is of [`REASONS`]. The answer
/// repeats `number`.
pub fn report(number: u32, guid: u64, reason: u8, words: &str) -> Vec<u8> {
    Writer::new(68, 102).u32(number).u64(guid).u8(reason).text(words).done()
}

/// Ask a player to trade. The server only answers when it works, or when they refuse.
pub fn ask_trade(me: u64, other: u64) -> [Vec<u8>; 2] {
    wheel(me, other, osfr_tools::player_radial::TRADE_ENTRY_ID)
}

fn on_trade(kind: u8, session: u32) -> Writer {
    Writer::family(59).u8(kind).u32(session)
}

pub fn answer_trade(session: u32, yes: bool) -> Vec<u8> {
    on_trade(3, session).u8(yes.into()).done()
}

/// The last yes. `counter` is that of the offers the player saw: the server refuses any other.
pub fn accept_trade(session: u32, counter: u32) -> Vec<u8> {
    on_trade(6, session).u32(counter).done()
}

pub fn cancel_trade(session: u32) -> Vec<u8> {
    on_trade(7, session).done()
}

pub fn lock_trade(session: u32, counter: u32, on: bool) -> Vec<u8> {
    on_trade(8, session).u32(counter).u8(on.into()).done()
}

/// Put this much of an own thing on the table altogether; 0 takes it off.
pub fn offer_item(session: u32, item: i32, count: u32) -> Vec<u8> {
    on_trade(9, session).i32(item).u32(count).done()
}

pub fn offer_coins(session: u32, coins: u32) -> Vec<u8> {
    on_trade(10, session).u32(coins).done()
}

pub fn create_guild(name: &str) -> Vec<u8> {
    Writer::new(129, 1).text(name).text("").text("").done()
}

pub fn disband_guild(guild: u64) -> Vec<u8> {
    Writer::new(129, 2).u64(guild).done()
}

pub fn invite_to_guild(guild: u64, shown: &str) -> Vec<u8> {
    Writer::new(129, 3).u64(guild).u64(0).text(shown).done()
}

pub fn promote(guild: u64, member: u64, up: bool) -> Vec<u8> {
    Writer::new(129, if up { 4 } else { 5 }).u64(guild).u64(member).done()
}

pub fn remove_from_guild(guild: u64, member: u64) -> Vec<u8> {
    Writer::new(129, 6).u64(guild).u64(member).done()
}

pub fn leave_guild(guild: u64) -> Vec<u8> {
    Writer::new(129, 7).u64(guild).done()
}

pub fn answer_guild(guild: u64, yes: bool) -> Vec<u8> {
    Writer::new(129, if yes { 8 } else { 9 }).u64(guild).done()
}

pub fn set_motto(guild: u64, text: &str) -> Vec<u8> {
    Writer::new(129, 11).u64(guild).text(text).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::{guilds, social_lists};
    use std::collections::{BTreeMap, BTreeSet};

    /// Read against the server's public writers, whole or not at all.
    #[test]
    fn lists_are_read_as_the_server_writes_them_and_never_by_half() {
        let named = |first: &str| social_lists::SocialName::new(first, "Fern").unwrap();
        let friends = BTreeMap::from([(7, named("Willow")), (9, named("Rowan"))]);
        let list = social_lists::encode_friend_list(&friends, &BTreeSet::from([9])).unwrap();
        let friend = |guid, name: &str, online| Friend { guid, name: Name::split(name), online };
        // The row of the friend who is online is last: its numbers end 14 bytes before the end. With
        // eight of them (the PC client's count) and with seven (servers up to 0.5.1).
        let away = social_lists::encode_friend_list(&friends, &BTreeSet::new()).unwrap();
        let numbers = (list.len() - away.len() - 6) / 4;
        assert!(matches!(numbers, 7 | 8), "{numbers}");
        let at = list.len() - 14 - numbers * 4;
        let rowan = BTreeMap::from([(9, named("Rowan"))]);
        let row = list.len() + 7 - social_lists::encode_friend_list(&rowan, &BTreeSet::from([9])).unwrap().len();
        for count in [7, 8] {
            let list = [&list[..at], &vec![0; count * 4], &list[list.len() - 14..]].concat();
            let both = vec![friend(7, "Willow Fern", false), friend(9, "Rowan Fern", true)];
            assert_eq!(news(&list), Some(News::Friends(both)), "{count}");
            let added = [&[74, 0, 6][..], &list[row..]].concat();
            assert_eq!(news(&added), Some(News::FriendAdded(friend(9, "Rowan Fern", true))), "{count}");
            for end in 0..list.len() {
                // Four bytes less than eight numbers is a list with seven.
                assert_eq!(news(&list[..end]).is_some(), count == 8 && end + 4 == list.len(), "{count} {end}");
            }
        }
        let ignored = social_lists::encode_ignore_list(&friends).unwrap();
        let rows = vec![(7, "Willow Fern".to_owned()), (9, "Rowan Fern".to_owned())];
        assert_eq!(news(&ignored), Some(News::Ignored(rows)));
        let member = guilds::member_status_message(1, 5, 7, &NameData::new("Willow", "Fern"), guilds::GuildRank::Officer, true, 4);
        assert!(matches!(
            news(&member.bytes),
            Some(News::Guild(GuildNews::Member { guild: 5, member, news: MemberNews::Promoted })) if member.rank == Rank::Officer
        ));
        let said = say(Channel::Tell, Some(&Name::split("Rowan Fern")), 0, "hello").unwrap();
        assert!(matches!(news(&said), Some(News::Line { channel: Channel::Tell, to, text, .. }) if to == "Rowan Fern" && text == "hello"));
        for whole in [&ignored, &said] {
            for end in 0..whole.len() {
                assert_eq!(news(&whole[..end]), None);
            }
        }
        // More rows than bytes, and more than anybody has.
        assert_eq!(news(&[&[74, 0, 1][..], &[255; 4], &[0; 64]].concat()), None);
    }

    #[test]
    fn a_report_is_answered_whole_or_not_at_all() {
        let said = [&[68, 0, 103, 0, 3, 0, 0, 0][..], &9u64.to_le_bytes(), &[1]].concat();
        assert_eq!(news(&said), Some(News::Reported { number: 3, answer: Reported::TooMany }));
        assert!((0..said.len()).all(|end| news(&said[..end]).is_none()));
        assert_eq!(news(&[68, 0, 101, 0, 1]), Some(News::TakesReports));
        assert_eq!(report(3, 9, 2, "hm"), [&[68, 0, 102, 0, 3, 0, 0, 0][..], &9u64.to_le_bytes(), &[2, 2, 0, 0, 0], b"hm"].concat());
    }

    #[test]
    fn a_group_list_is_read_from_old_and_new_servers() {
        let member = |guid, first: &str| social_lists::GroupMemberRecord {
            guid,
            name: social_lists::GroupRecordName { fields: [0; 3], first: first.into(), last: "Fern".into() },
            opaque_fields: [0; 7],
            flags: [true, false],
            minigame_type: 3,
        };
        let count = |many: u32| many.to_le_bytes().to_vec();
        let both = [member(7, "Willow"), member(9, "Rowan")].map(|one| one.encode().unwrap()).concat();
        let mate = |guid, name: &str| Mate { guid, name: Name::split(name) };
        let mates = vec![mate(7, "Willow Fern"), mate(9, "Rowan Fern")];
        for (before, name) in [(vec![], "new"), (count(0), "old")] {
            let list = |many, rows: &[u8]| [&[40, 0, 8, 0][..], &before, &count(many), rows].concat();
            let whole = list(2, &both);
            assert_eq!(news(&whole), Some(News::Group(mates.clone())), "{name}");
            assert_eq!(news(&list(0, &[])), Some(News::Group(vec![])), "{name}");
            assert_eq!(news(&whole[..whole.len() - 1]), None, "{name}");
            assert_eq!(news(&list(u32::MAX, &both)), None, "{name}");
        }
    }

    #[test]
    fn a_group_answer_repeats_the_invitation() {
        let ask = invite_to_group(&Name::split("Rowan Fern"));
        let Some(News::GroupAsks(invite)) = news(&ask) else { panic!("not read") };
        let yes = answer_group(&invite, true);
        assert_eq!((yes.len(), &yes[4..ask.len() - 20], yes[ask.len() - 20]), (ask.len() + 1, &ask[4..ask.len() - 20], 1));
        assert_eq!(news(&yes), Some(News::GroupAnswer { name: Name::split("Rowan Fern"), yes: true }));
    }
}
