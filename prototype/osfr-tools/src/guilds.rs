//! World-server guild state and family-129 request decoding.
//!
//! Packet layouts below come from the shipped client readers/writers cited at each arm.
//! Guild names, rank permissions, size limits, succession, invite expiry and storage are (R).

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read},
    path::Path,
};

use crate::social_chat::{NameData, put_name_data};

mod rename;
pub use rename::{end_name_purchase, is_guild_name_request, refuse_name_request};

pub const GUILD_FAMILY: u16 = 129;
pub const MAX_GUILD_MEMBERS: usize = 100; // (R) Wiki-era cap; no cap is encoded by the client.
const SCHEMA_VERSION: u32 = 1; // (R) Local server-wide JSON format.
const MAX_STORE_BYTES: usize = 1 << 20;
const MAX_PACKET_BYTES: usize = 64 << 10; // (R) Bound message memory before parsing.
const MAX_WIRE_STRING_BYTES: usize = 4096; // (R) The client length-prefix has no recovered cap.
const MAX_GUILD_NAME_CHARS: usize = 32; // (R) Client name-validation bounds were not recovered.
const MAX_MOTD_BYTES: usize = 1024; // (R) Client only exposes a "too long" result key.

/// Rank ids and permissions are reconstructed policy (R); the client exposes four display names.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[repr(u8)]
pub enum GuildRank {
    Leader = 1,
    Officer = 2,
    Member = 3,
    Recruit = 4,
}

impl GuildRank {
    fn promote(self) -> Option<Self> {
        match self {
            Self::Leader => None,
            Self::Officer => Some(Self::Leader),
            Self::Member => Some(Self::Officer),
            Self::Recruit => Some(Self::Member),
        }
    }

    fn demote(self) -> Option<Self> {
        match self {
            Self::Leader => Some(Self::Officer),
            Self::Officer => Some(Self::Member),
            Self::Member => Some(Self::Recruit),
            Self::Recruit => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildMember {
    pub character_guid: u64,
    pub rank: GuildRank,
    /// Display-name snapshot, refreshed at login; the client's `NameData` (three numeric
    /// fields stay 0 because character identity supplies none).
    #[serde(default)]
    pub name: NameData,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guild {
    pub guid: u64,
    pub name: String,
    pub motd: String,
    pub members: BTreeMap<u64, GuildMember>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CharacterGuildRef {
    pub character_guid: u64,
    pub guild_guid: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuildRosterEntry {
    pub character_guid: u64,
    pub rank: GuildRank,
    pub online: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuildResultCode {
    NameNotValid,
    NameAlreadyExists,
    CantRenameAtThisTime,
    MotdTooLong,
    MemberCountExceeded,
    InMaxGuilds,
    InviteeInMaxGuilds,
    InvitePlayerNotFound,
    CreateRequirementsNotMet,
    PromoteAtMaxRank,
    PromoteAtMinRank,
    PromoteCantPromoteAbove,
    PromoteCantDemoteAbove,
    RemoveCantRemoveAbove,
    NotHighRankToDelete,
    NotHighRankToUpdateMotd,
    NotHighRankToInvite,
    NotHighRankToPromote,
    NotHighRankToDemote,
    NotHighRankToRemove,
}

impl GuildResultCode {
    /// Locale keys read from the client for family 129/23 (`00b1ee10`, `00b1cd30`).
    pub const fn client_key(self) -> &'static str {
        match self {
            Self::NameNotValid => "GuildNameNotValid",
            Self::NameAlreadyExists => "GuildNameAlreadyExists",
            Self::CantRenameAtThisTime => "GuildCantRenameAtThisTime",
            Self::MotdTooLong => "GuildMotdTooLong",
            Self::MemberCountExceeded => "GuildMemberCountExceeded",
            Self::InMaxGuilds => "GuildInMaxGuilds",
            Self::InviteeInMaxGuilds => "GuildInviteeInMaxGuilds",
            Self::InvitePlayerNotFound => "GuildInvitePlayerNotFound",
            Self::CreateRequirementsNotMet => "GuildCreateRequirementsNotMet",
            Self::PromoteAtMaxRank => "GuildPromoteAtMaxRank",
            Self::PromoteAtMinRank => "GuildPromoteAtMinRank",
            Self::PromoteCantPromoteAbove => "GuildPromoteCantPromoteAbove",
            Self::PromoteCantDemoteAbove => "GuildPromoteCantDemoteAbove",
            Self::RemoveCantRemoveAbove => "GuildRemoveCantRemoveAbove",
            Self::NotHighRankToDelete => "GuildNotHighRankToDelete",
            Self::NotHighRankToUpdateMotd => "GuildNotHighRankToUpdateMotd",
            Self::NotHighRankToInvite => "GuildNotHighRankToInvite",
            Self::NotHighRankToPromote => "GuildNotHighRankToPromote",
            Self::NotHighRankToDemote => "GuildNotHighRankToDemote",
            Self::NotHighRankToRemove => "GuildNotHighRankToRemove",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuildError {
    Client(GuildResultCode),
    GuildNotFound,
    CharacterNotMember,
    DifferentGuild,
    InviteNotPending,
    InviteAlreadyPending,
    SelfAction,
    InvalidCharacter,
    InvalidInviteDuration,
    NotGuildLeader,
}

impl GuildError {
    pub const fn client_code(self) -> Option<GuildResultCode> {
        match self {
            Self::Client(code) => Some(code),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GuildNoticeKind {
    InviteReceived { inviter_guid: u64 },
    InviteAccepted { member_guid: u64 },
    InviteDeclined { target_guid: u64 },
    InviteTimedOut { target_guid: u64 },
    MemberJoined { member_guid: u64 },
    MemberLeft { member_guid: u64 },
    MemberKicked { member_guid: u64 },
    RankChanged { member_guid: u64, rank: GuildRank },
    LeadershipTransferred { from_guid: u64, to_guid: u64 },
    PresenceChanged { member_guid: u64, online: bool },
    MotdChanged { actor_guid: u64 },
    Disbanded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Typed state changes for the host to route; member-status payload fields remain partly opaque.
pub struct GuildNotice {
    pub recipient_guid: u64,
    pub guild_guid: u64,
    pub kind: GuildNoticeKind,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedGuildStore {
    next_guild_guid: u64,
    guilds: BTreeMap<u64, Guild>,
    character_refs: BTreeMap<u64, CharacterGuildRef>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuildDocument {
    schema_version: u32,
    store: PersistedGuildStore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PendingInvite {
    guild_guid: u64,
    inviter_guid: u64,
    expires_at_ms: u64,
}

/// Persisted guilds and character-to-guild references; presence and invites are runtime-only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuildStore {
    next_guild_guid: u64,
    guilds: BTreeMap<u64, Guild>,
    character_refs: BTreeMap<u64, CharacterGuildRef>,
    /// Live members. The 129/22 roster row bool (`00b1bfc0`) and 129/17 presence read this.
    online: BTreeSet<u64>,
    /// Runtime invitations only (never persisted); expiry is applied on use and swept lazily.
    pending_invites: BTreeMap<u64, PendingInvite>,
}

impl Default for GuildStore {
    fn default() -> Self {
        Self::new()
    }
}

impl GuildStore {
    pub fn new() -> Self {
        Self {
            next_guild_guid: 1,
            guilds: BTreeMap::new(),
            character_refs: BTreeMap::new(),
            online: BTreeSet::new(),
            pending_invites: BTreeMap::new(),
        }
    }

    pub fn guild(&self, guild_guid: u64) -> Option<&Guild> {
        self.guilds.get(&guild_guid)
    }

    pub fn guild_guid_for(&self, character_guid: u64) -> Option<u64> {
        self.character_refs
            .get(&character_guid)
            .map(|reference| reference.guild_guid)
    }

    pub fn character_guild_ref(&self, character_guid: u64) -> Option<CharacterGuildRef> {
        self.character_refs.get(&character_guid).copied()
    }

    pub fn is_online(&self, character_guid: u64) -> bool {
        self.online.contains(&character_guid)
    }

    /// Mark a live member online without a presence notice (a guild's creator is connected
    /// by definition). Returns whether the member was offline before.
    pub fn mark_online(&mut self, character_guid: u64) -> bool {
        self.online.insert(character_guid)
    }

    /// A runtime invitation exists for this character; its expiry is applied on use.
    pub fn has_pending_invite(&self, character_guid: u64) -> bool {
        self.pending_invites.contains_key(&character_guid)
    }

    /// The inviter comes from the pending row, never an answer's client-supplied GUID.
    pub fn pending_inviter(&self, target: u64, guild: u64) -> Option<u64> {
        self.pending_invites
            .get(&target)
            .filter(|invite| invite.guild_guid == guild)
            .map(|invite| invite.inviter_guid)
    }

    fn revoke_invites_from(&mut self, inviter: u64) {
        self.pending_invites
            .retain(|_, invite| invite.inviter_guid != inviter);
    }

    fn available_name<'a>(&self, name: &'a str, except: Option<u64>) -> Result<&'a str, GuildError> {
        let name =
            normalize_guild_name(name).ok_or(GuildError::Client(GuildResultCode::NameNotValid))?;
        // (R) A name cannot hold stars, so a listed word in it is refused like a character's.
        if crate::name_filter::refuses(name) {
            return Err(GuildError::Client(GuildResultCode::NameNotValid));
        }
        // (R) Creation, rename checks and commits use the persisted Unicode lowercase key.
        let key = name.to_lowercase();
        if self
            .guilds
            .values()
            .any(|guild| Some(guild.guid) != except && guild.name.to_lowercase() == key)
        {
            return Err(GuildError::Client(GuildResultCode::NameAlreadyExists));
        }
        Ok(name)
    }

    /// (R) Enforce locale-described eligibility and one-guild membership through caller state.
    pub fn create_guild(
        &mut self,
        founder_guid: u64,
        name: &str,
        founder_name: &NameData,
        eligible: bool,
    ) -> Result<u64, GuildError> {
        if founder_guid == 0 {
            return Err(GuildError::InvalidCharacter);
        }
        if self.character_refs.contains_key(&founder_guid) {
            return Err(GuildError::Client(GuildResultCode::InMaxGuilds));
        }
        if !eligible {
            return Err(GuildError::Client(
                GuildResultCode::CreateRequirementsNotMet,
            ));
        }
        let name = self.available_name(name, None)?;
        let guild_guid = self.next_guild_guid;
        self.next_guild_guid = guild_guid
            .checked_add(1)
            .ok_or(GuildError::InvalidCharacter)?;
        let mut members = BTreeMap::new();
        // (R) The creator starts as Leader; the client exposes the role but not its wire id.
        members.insert(
            founder_guid,
            GuildMember {
                character_guid: founder_guid,
                rank: GuildRank::Leader,
                name: founder_name.clone(),
            },
        );
        self.guilds.insert(
            guild_guid,
            Guild {
                guid: guild_guid,
                name: name.to_owned(),
                motd: String::new(),
                members,
            },
        );
        self.character_refs.insert(
            founder_guid,
            CharacterGuildRef {
                character_guid: founder_guid,
                guild_guid,
            },
        );
        Ok(guild_guid)
    }

    pub fn invite(
        &mut self,
        actor_guid: u64,
        claimed_guild_guid: u64,
        target_guid: u64,
        target_ignores_actor: bool,
        auto_refuse: bool,
        now_ms: u64,
        invite_window_ms: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        if actor_guid == 0 || target_guid == 0 || actor_guid == target_guid {
            return Err(GuildError::Client(GuildResultCode::InvitePlayerNotFound));
        }
        if invite_window_ms == 0 {
            return Err(GuildError::InvalidInviteDuration);
        }
        let expires_at_ms = now_ms
            .checked_add(invite_window_ms)
            .ok_or(GuildError::InvalidInviteDuration)?;
        let guild_guid = self
            .guild_guid_for(actor_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        if guild_guid != claimed_guild_guid {
            return Err(GuildError::DifferentGuild);
        }
        let guild = self
            .guilds
            .get(&guild_guid)
            .ok_or(GuildError::GuildNotFound)?;
        let actor_rank = guild
            .members
            .get(&actor_guid)
            .ok_or(GuildError::CharacterNotMember)?
            .rank;
        // (R) Leader and Officer may invite; client error keys show an invite permission gate.
        if !matches!(actor_rank, GuildRank::Leader | GuildRank::Officer) {
            return Err(GuildError::Client(GuildResultCode::NotHighRankToInvite));
        }
        if target_ignores_actor {
            // (R) Do not disclose membership or an ignore relationship through an invitation.
            return Err(GuildError::Client(GuildResultCode::InvitePlayerNotFound));
        }
        // (R) Enforce the client's one-guild-per-character rule on the server.
        if self.character_refs.contains_key(&target_guid) {
            return Err(GuildError::Client(GuildResultCode::InviteeInMaxGuilds));
        }
        if guild.members.len() >= MAX_GUILD_MEMBERS {
            return Err(GuildError::Client(GuildResultCode::MemberCountExceeded));
        }
        // (R) A live invitation blocks a second one; an expired row never does.
        if self
            .pending_invites
            .get(&target_guid)
            .is_some_and(|pending| now_ms < pending.expires_at_ms)
        {
            return Err(GuildError::InviteAlreadyPending);
        }
        self.pending_invites.remove(&target_guid);
        if auto_refuse {
            // The client's AutoRefuse option sends the ordinary family-129/9 decline (`00a0f130`).
            return Ok(vec![self.notice(
                actor_guid,
                guild_guid,
                GuildNoticeKind::InviteDeclined { target_guid },
            )]);
        }
        // (R) The caller supplies the invitation window because the client exposes no server TTL.
        self.pending_invites.insert(
            target_guid,
            PendingInvite {
                guild_guid,
                inviter_guid: actor_guid,
                expires_at_ms,
            },
        );
        Ok(vec![self.notice(
            target_guid,
            guild_guid,
            GuildNoticeKind::InviteReceived {
                inviter_guid: actor_guid,
            },
        )])
    }

    pub fn accept_invite(
        &mut self,
        target_guid: u64,
        guild_guid: u64,
        now_ms: u64,
        target_ignores_inviter: bool,
        member_name: &NameData,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let pending = *self
            .pending_invites
            .get(&target_guid)
            .ok_or(GuildError::InviteNotPending)?;
        if pending.guild_guid != guild_guid {
            return Err(GuildError::InviteNotPending);
        }
        // (R) An ignore added after the pop-up also suppresses replies to the inviter.
        if target_ignores_inviter {
            self.pending_invites.remove(&target_guid);
            return Ok(Vec::new());
        }
        // (R) Expire using the caller's monotonic clock and supplied invite window.
        if now_ms >= pending.expires_at_ms {
            self.pending_invites.remove(&target_guid);
            return Ok(vec![self.notice(
                pending.inviter_guid,
                guild_guid,
                GuildNoticeKind::InviteTimedOut { target_guid },
            )]);
        }
        // (R) Membership and capacity are rechecked at acceptance to avoid stale invites.
        // A refusal here must leave the pending invitation untouched (checklist 1).
        if self.character_refs.contains_key(&target_guid) {
            return Err(GuildError::Client(GuildResultCode::InviteeInMaxGuilds));
        }
        let Some(guild) = self.guilds.get(&guild_guid) else {
            return Err(GuildError::GuildNotFound);
        };
        if guild.members.len() >= MAX_GUILD_MEMBERS {
            return Err(GuildError::Client(GuildResultCode::MemberCountExceeded));
        }
        self.pending_invites.remove(&target_guid);
        let guild = self
            .guilds
            .get_mut(&guild_guid)
            .ok_or(GuildError::GuildNotFound)?;
        // (R) New members start at the least privileged rank.
        guild.members.insert(
            target_guid,
            GuildMember {
                character_guid: target_guid,
                rank: GuildRank::Recruit,
                name: member_name.clone(),
            },
        );
        self.character_refs.insert(
            target_guid,
            CharacterGuildRef {
                character_guid: target_guid,
                guild_guid,
            },
        );
        self.online.insert(target_guid);
        let mut notices = vec![self.notice(
            pending.inviter_guid,
            guild_guid,
            GuildNoticeKind::InviteAccepted {
                member_guid: target_guid,
            },
        )];
        notices.extend(self.broadcast(
            guild_guid,
            GuildNoticeKind::MemberJoined {
                member_guid: target_guid,
            },
            None,
        ));
        Ok(notices)
    }

    pub fn decline_invite(
        &mut self,
        target_guid: u64,
        guild_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        self.finish_invite(target_guid, guild_guid, false)
    }

    pub fn timeout_invite(
        &mut self,
        target_guid: u64,
        guild_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        self.finish_invite(target_guid, guild_guid, true)
    }

    /// Reclaim invitations whose pop-up is long gone. A live pop-up times out on the client
    /// (129/10); this bounds the map when the target never answered, so forged or offline
    /// targets cannot grow it without limit. One extra window of grace lets a late accept
    /// still tell the inviter it timed out.
    fn expire_invites(&mut self, now_ms: u64, window_ms: u64) {
        let cutoff = now_ms.saturating_sub(window_ms);
        self.pending_invites
            .retain(|_, invite| invite.expires_at_ms > cutoff);
    }

    fn finish_invite(
        &mut self,
        target_guid: u64,
        guild_guid: u64,
        timed_out: bool,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let pending = *self
            .pending_invites
            .get(&target_guid)
            .ok_or(GuildError::InviteNotPending)?;
        if pending.guild_guid != guild_guid {
            return Err(GuildError::InviteNotPending);
        }
        self.pending_invites.remove(&target_guid);
        let kind = if timed_out {
            GuildNoticeKind::InviteTimedOut { target_guid }
        } else {
            GuildNoticeKind::InviteDeclined { target_guid }
        };
        Ok(vec![self.notice(pending.inviter_guid, guild_guid, kind)])
    }

    pub fn leave(&mut self, character_guid: u64) -> Result<Vec<GuildNotice>, GuildError> {
        let guild_guid = self
            .guild_guid_for(character_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        let is_leader = self.guilds[&guild_guid].members[&character_guid].rank == GuildRank::Leader;
        if !is_leader {
            // (R) A normal leave removes membership immediately.
            let was_online = self.online.remove(&character_guid);
            self.remove_member(guild_guid, character_guid);
            let mut notices = self.broadcast(
                guild_guid,
                GuildNoticeKind::MemberLeft {
                    member_guid: character_guid,
                },
                None,
            );
            if was_online {
                notices.push(self.notice(
                    character_guid,
                    guild_guid,
                    GuildNoticeKind::MemberLeft {
                        member_guid: character_guid,
                    },
                ));
            }
            return Ok(notices);
        }

        // (R) A final leader leaving dissolves the one-member guild.
        let successor = self.guilds[&guild_guid]
            .members
            .values()
            .filter(|member| member.character_guid != character_guid)
            .min_by_key(|member| (member.rank, member.character_guid))
            .map(|member| member.character_guid);
        let Some(successor_guid) = successor else {
            return Ok(self.disband_guild(guild_guid));
        };

        // (R) On leader departure, promote the highest existing rank; GUID breaks rank ties.
        self.member_mut(guild_guid, successor_guid)?.rank = GuildRank::Leader;
        let was_online = self.online.remove(&character_guid);
        self.remove_member(guild_guid, character_guid);
        // The successor's client record is promoted (status 4, rank Leader); the departing
        // leader and the rest see the membership removed (status 3), never a demotion.
        let mut notices = self.broadcast(
            guild_guid,
            GuildNoticeKind::RankChanged {
                member_guid: successor_guid,
                rank: GuildRank::Leader,
            },
            None,
        );
        notices.extend(self.broadcast(
            guild_guid,
            GuildNoticeKind::MemberLeft {
                member_guid: character_guid,
            },
            None,
        ));
        if was_online {
            notices.push(self.notice(
                character_guid,
                guild_guid,
                GuildNoticeKind::MemberLeft {
                    member_guid: character_guid,
                },
            ));
        }
        Ok(notices)
    }

    pub fn kick(
        &mut self,
        actor_guid: u64,
        target_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let (guild_guid, actor_rank, target_rank) =
            self.same_guild_ranks(actor_guid, target_guid)?;
        if actor_guid == target_guid {
            return Err(GuildError::SelfAction);
        }
        self.require_manage_target(
            actor_rank,
            target_rank,
            GuildResultCode::NotHighRankToRemove,
            GuildResultCode::RemoveCantRemoveAbove,
        )?;
        let target_was_online = self.online.remove(&target_guid);
        self.remove_member(guild_guid, target_guid);
        let mut notices = self.broadcast(
            guild_guid,
            GuildNoticeKind::MemberKicked {
                member_guid: target_guid,
            },
            None,
        );
        if target_was_online {
            notices.push(self.notice(
                target_guid,
                guild_guid,
                GuildNoticeKind::MemberKicked {
                    member_guid: target_guid,
                },
            ));
        }
        Ok(notices)
    }

    pub fn promote(
        &mut self,
        actor_guid: u64,
        target_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let (guild_guid, actor_rank, target_rank) =
            self.same_guild_ranks(actor_guid, target_guid)?;
        if actor_guid == target_guid {
            return Err(GuildError::SelfAction);
        }
        self.require_manage_target(
            actor_rank,
            target_rank,
            GuildResultCode::NotHighRankToPromote,
            GuildResultCode::PromoteCantPromoteAbove,
        )?;
        if target_rank == GuildRank::Officer {
            // (R) A promote request cannot mint a second Leader; use explicit succession instead.
            return Err(GuildError::Client(GuildResultCode::PromoteAtMaxRank));
        }
        let new_rank = target_rank
            .promote()
            .ok_or(GuildError::Client(GuildResultCode::PromoteAtMaxRank))?;
        self.member_mut(guild_guid, target_guid)?.rank = new_rank;
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::RankChanged {
                member_guid: target_guid,
                rank: new_rank,
            },
            None,
        ))
    }

    pub fn demote(
        &mut self,
        actor_guid: u64,
        target_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let (guild_guid, actor_rank, target_rank) =
            self.same_guild_ranks(actor_guid, target_guid)?;
        if actor_guid == target_guid {
            return Err(GuildError::SelfAction);
        }
        self.require_manage_target(
            actor_rank,
            target_rank,
            GuildResultCode::NotHighRankToDemote,
            GuildResultCode::PromoteCantDemoteAbove,
        )?;
        let new_rank = target_rank
            .demote()
            .ok_or(GuildError::Client(GuildResultCode::PromoteAtMinRank))?;
        if target_rank == GuildRank::Officer {
            self.revoke_invites_from(target_guid);
        }
        self.member_mut(guild_guid, target_guid)?.rank = new_rank;
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::RankChanged {
                member_guid: target_guid,
                rank: new_rank,
            },
            None,
        ))
    }

    pub fn transfer_leadership(
        &mut self,
        actor_guid: u64,
        target_guid: u64,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let (guild_guid, actor_rank, _) = self.same_guild_ranks(actor_guid, target_guid)?;
        if actor_guid == target_guid {
            return Err(GuildError::SelfAction);
        }
        // (R) Only the current leader may transfer leadership.
        if actor_rank != GuildRank::Leader {
            return Err(GuildError::NotGuildLeader);
        }
        // same_guild_ranks checked both entries before either rank is changed.
        self.member_mut(guild_guid, actor_guid)?.rank = GuildRank::Officer;
        self.member_mut(guild_guid, target_guid)?.rank = GuildRank::Leader;
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::LeadershipTransferred {
                from_guid: actor_guid,
                to_guid: target_guid,
            },
            None,
        ))
    }

    pub fn disband(&mut self, actor_guid: u64) -> Result<Vec<GuildNotice>, GuildError> {
        let guild_guid = self
            .guild_guid_for(actor_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        let rank = self.guilds[&guild_guid].members[&actor_guid].rank;
        // (R) Only the current Leader may disband; the client exposes a delete gate, not the matrix.
        if rank != GuildRank::Leader {
            return Err(GuildError::Client(GuildResultCode::NotHighRankToDelete));
        }
        Ok(self.disband_guild(guild_guid))
    }

    pub fn set_motd(
        &mut self,
        actor_guid: u64,
        motd: &str,
    ) -> Result<Vec<GuildNotice>, GuildError> {
        let guild_guid = self
            .guild_guid_for(actor_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        let rank = self.guilds[&guild_guid].members[&actor_guid].rank;
        // (R) Leader and Officer may update the MOTD; cap follows the client's localized error.
        if !matches!(rank, GuildRank::Leader | GuildRank::Officer) {
            return Err(GuildError::Client(GuildResultCode::NotHighRankToUpdateMotd));
        }
        // (R) Bound the text and reject control characters; it is echoed to every member.
        if motd.len() > MAX_MOTD_BYTES || motd.chars().any(char::is_control) {
            return Err(GuildError::Client(GuildResultCode::MotdTooLong));
        }
        self.guilds.get_mut(&guild_guid).ok_or(GuildError::GuildNotFound)?.motd = motd.to_owned();
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::MotdChanged { actor_guid },
            None,
        ))
    }

    pub fn login(&mut self, character_guid: u64) -> Result<Vec<GuildNotice>, GuildError> {
        let guild_guid = self
            .guild_guid_for(character_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        // (R) Presence notices fan out to connected guild members; repeat login is idempotent.
        if !self.mark_online(character_guid) {
            return Ok(Vec::new());
        }
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::PresenceChanged {
                member_guid: character_guid,
                online: true,
            },
            Some(character_guid),
        ))
    }

    pub fn logout(&mut self, character_guid: u64) -> Result<Vec<GuildNotice>, GuildError> {
        let pending = self.pending_invites.remove(&character_guid);
        let Some(guild_guid) = self.guild_guid_for(character_guid) else {
            return pending.map(|_| Vec::new()).ok_or(GuildError::CharacterNotMember);
        };
        self.revoke_invites_from(character_guid);
        // (R) Logout notices fan out to members still online afterward.
        if !self.online.remove(&character_guid) {
            return Ok(Vec::new());
        }
        Ok(self.broadcast(
            guild_guid,
            GuildNoticeKind::PresenceChanged {
                member_guid: character_guid,
                online: false,
            },
            None,
        ))
    }

    /// Character names are resolved by the host from character records using each GUID.
    pub fn roster(&self, guild_guid: u64) -> Option<Vec<GuildRosterEntry>> {
        self.guilds.get(&guild_guid).map(|guild| {
            guild
                .members
                .values()
                .map(|member| GuildRosterEntry {
                    character_guid: member.character_guid,
                    rank: member.rank,
                    online: self.online.contains(&member.character_guid),
                })
                .collect()
        })
    }

    /// Refresh one member's display-name snapshot. Returns whether the store changed.
    pub fn set_member_name(&mut self, character_guid: u64, name: &NameData) -> bool {
        if !name.is_valid() {
            return false;
        }
        let Some(guild_guid) = self.guild_guid_for(character_guid) else {
            return false;
        };
        let member = self
            .guilds
            .get_mut(&guild_guid)
            .and_then(|guild| guild.members.get_mut(&character_guid));
        let Some(member) = member else {
            return false;
        };
        if member.name == *name {
            return false;
        }
        member.name = name.clone();
        true
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(&GuildDocument {
            schema_version: SCHEMA_VERSION,
            store: PersistedGuildStore {
                next_guild_guid: self.next_guild_guid,
                guilds: self.guilds.clone(),
                character_refs: self.character_refs.clone(),
            },
        })
        .map_err(invalid_data)?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err(invalid_data("guild store exceeds 1 MiB"));
        }
        crate::character_store::replace_bytes(path, &bytes)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        file.take((MAX_STORE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err(invalid_data("guild store exceeds 1 MiB"));
        }
        let document: GuildDocument = serde_json::from_slice(&bytes).map_err(invalid_data)?;
        if document.schema_version != SCHEMA_VERSION {
            return Err(invalid_data("unsupported guild store schema version"));
        }
        let store = Self {
            next_guild_guid: document.store.next_guild_guid,
            guilds: document.store.guilds,
            character_refs: document.store.character_refs,
            online: BTreeSet::new(),
            pending_invites: BTreeMap::new(),
        };
        store.validate()?;
        Ok(store)
    }

    fn member_mut(&mut self, guild: u64, member: u64) -> Result<&mut GuildMember, GuildError> {
        self.guilds
            .get_mut(&guild)
            .ok_or(GuildError::GuildNotFound)?
            .members
            .get_mut(&member)
            .ok_or(GuildError::CharacterNotMember)
    }

    fn same_guild_ranks(
        &self,
        actor_guid: u64,
        target_guid: u64,
    ) -> Result<(u64, GuildRank, GuildRank), GuildError> {
        let actor_guild = self
            .guild_guid_for(actor_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        let target_guild = self
            .guild_guid_for(target_guid)
            .ok_or(GuildError::CharacterNotMember)?;
        if actor_guild != target_guild {
            return Err(GuildError::DifferentGuild);
        }
        let guild = self
            .guilds
            .get(&actor_guild)
            .ok_or(GuildError::GuildNotFound)?;
        let actor_rank = guild
            .members
            .get(&actor_guid)
            .ok_or(GuildError::CharacterNotMember)?
            .rank;
        let target_rank = guild
            .members
            .get(&target_guid)
            .ok_or(GuildError::CharacterNotMember)?
            .rank;
        Ok((actor_guild, actor_rank, target_rank))
    }

    fn require_manage_target(
        &self,
        actor_rank: GuildRank,
        target_rank: GuildRank,
        permission_error: GuildResultCode,
        above_error: GuildResultCode,
    ) -> Result<(), GuildError> {
        // (R) Leader manages all lower ranks; Officer manages Member and Recruit only.
        if !matches!(actor_rank, GuildRank::Leader | GuildRank::Officer) {
            return Err(GuildError::Client(permission_error));
        }
        if actor_rank != GuildRank::Leader && target_rank <= actor_rank {
            return Err(GuildError::Client(above_error));
        }
        Ok(())
    }

    fn remove_member(&mut self, guild_guid: u64, character_guid: u64) {
        if let Some(guild) = self.guilds.get_mut(&guild_guid) {
            guild.members.remove(&character_guid);
        }
        self.character_refs.remove(&character_guid);
        self.pending_invites.remove(&character_guid);
        self.revoke_invites_from(character_guid);
    }

    fn disband_guild(&mut self, guild_guid: u64) -> Vec<GuildNotice> {
        let Some(guild) = self.guilds.get(&guild_guid) else {
            return Vec::new();
        };
        let members: Vec<u64> = guild.members.keys().copied().collect();
        let notices = self.broadcast(guild_guid, GuildNoticeKind::Disbanded, None);
        self.guilds.remove(&guild_guid);
        for member in members {
            self.character_refs.remove(&member);
            self.online.remove(&member);
        }
        self.pending_invites
            .retain(|_, invite| invite.guild_guid != guild_guid);
        notices
    }

    fn broadcast(
        &self,
        guild_guid: u64,
        kind: GuildNoticeKind,
        include: Option<u64>,
    ) -> Vec<GuildNotice> {
        let Some(guild) = self.guilds.get(&guild_guid) else {
            return Vec::new();
        };
        guild
            .members
            .keys()
            .copied()
            .filter(|guid| self.online.contains(guid) || Some(*guid) == include)
            .map(|recipient_guid| self.notice(recipient_guid, guild_guid, kind.clone()))
            .collect()
    }

    fn notice(&self, recipient_guid: u64, guild_guid: u64, kind: GuildNoticeKind) -> GuildNotice {
        GuildNotice {
            recipient_guid,
            guild_guid,
            kind,
        }
    }

    fn validate(&self) -> io::Result<()> {
        if self.next_guild_guid == 0
            || self
                .guilds
                .last_key_value()
                .is_some_and(|(max_guid, _)| self.next_guild_guid <= *max_guid)
        {
            return Err(invalid_data("guild id allocator is invalid"));
        }
        let mut expected_refs = BTreeMap::new();
        let mut names = BTreeSet::new();
        for (guild_guid, guild) in &self.guilds {
            if *guild_guid == 0
                || guild.guid != *guild_guid
                || normalize_guild_name(&guild.name) != Some(guild.name.as_str())
                || guild.motd.len() > MAX_MOTD_BYTES
                || guild.motd.chars().any(char::is_control)
                || guild.members.is_empty()
                || guild.members.len() > MAX_GUILD_MEMBERS
                || !names.insert(guild.name.to_lowercase())
            {
                return Err(invalid_data("guild record is invalid"));
            }
            let mut leaders = 0;
            for (character_guid, member) in &guild.members {
                if *character_guid == 0
                    || member.character_guid != *character_guid
                    || !member.name.is_valid()
                    || expected_refs
                        .insert(
                            *character_guid,
                            CharacterGuildRef {
                                character_guid: *character_guid,
                                guild_guid: *guild_guid,
                            },
                        )
                        .is_some()
                {
                    return Err(invalid_data("guild member reference is invalid"));
                }
                leaders += usize::from(member.rank == GuildRank::Leader);
            }
            if leaders != 1 {
                return Err(invalid_data("guild must have exactly one leader"));
            }
        }
        if expected_refs != self.character_refs
            || self
                .character_refs
                .iter()
                .any(|(guid, reference)| *guid == 0 || reference.character_guid != *guid)
        {
            return Err(invalid_data(
                "character guild references do not match guild rosters",
            ));
        }
        Ok(())
    }
}

/// (R) Server invite window: longer than the client's 60 s pop-up, bounded like group invites.
pub const DEFAULT_INVITE_WINDOW_MS: u64 = 120_000;
pub const MAX_INVITE_WINDOW_MS: u64 = 600_000;

/// Server-to-client family-129 encoders. Field order comes from the client readers; field
/// meanings that the map does not resolve are documented per message and written as zero.
fn guild_header(sub: u16) -> Vec<u8> {
    let mut bytes = vec![GUILD_FAMILY as u8, (GUILD_FAMILY >> 8) as u8];
    bytes.extend_from_slice(&sub.to_le_bytes());
    bytes
}

/// `NameData` (`008e7290`) is written by `social_chat::put_name_data`; guilds and chat share
/// the one encoder.
fn default_guild_name(name: &NameData) -> String {
    let first: String = name.first.trim().chars().take(24).collect();
    if first.is_empty() {
        "New Guild".into()
    } else {
        format!("{first}'s Guild")
    }
}

/// 129/32 `GuildCanCreateGuildPacket` (`00b1bd30`): one boolean byte.
pub fn can_create_message(recipient_guid: u64, allowed: bool) -> GuildMessage {
    let mut bytes = guild_header(32);
    bytes.push(u8::from(allowed));
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/22 `GuildDataFullPacket` (`00b1e730` -> `00b1e160` -> `00b1d2d0`/`00b1bf30`).
///
/// The first leading pair keys the client's cached guild record (`00b1ec10` compares it).
/// The writer of the second pair is not recovered, so it repeats the guild guid (R).
/// Member items are keyed by the xor of the member guid halves, matching `0106e330`. The member
/// bool at `+180` is the online flag (`00b1bfc0`; `00b1b340` copies 129/17 `+172` into it), so
/// it is written from the store's live online set. The role body is read into role-entry
/// `+0..+0x10` by `00b19350`; `ResolveGuildRoleName` (`00b1a510`) looks the entry up by the
/// member's rank key, then reads `+8` as the default role id (1..4) and `+0xc` as the custom
/// name string id (-1 when unset). `+0x10` is the rank number the member list shows
/// (`00cb65f0` column Rank -> `0106dda0`): the friends window counts Leader 1 to Recruit 4 for
/// the title and the leader's buttons, and any other number reads "undefined". The role guid
/// at `+0` is written zero (R).
pub fn full_data_message(
    recipient_guid: u64,
    guild: &Guild,
    online: &BTreeSet<u64>,
) -> GuildMessage {
    let mut bytes = guild_header(22);
    bytes.extend_from_slice(&guild.guid.to_le_bytes());
    bytes.extend_from_slice(&guild.guid.to_le_bytes());
    put_string(&mut bytes, &guild.name);
    put_string(&mut bytes, &guild.motd);
    bytes.push(0); // (+0x68) unresolved boolean
    bytes.push(0); // (+0x69) unresolved boolean
    bytes.extend_from_slice(&(guild.members.len() as u32).to_le_bytes());
    for member in guild.members.values() {
        let key = (member.character_guid as u32) ^ ((member.character_guid >> 32) as u32);
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&member.character_guid.to_le_bytes());
        bytes.extend_from_slice(&(member.rank as u32).to_le_bytes());
        put_name_data(&mut bytes, &member.name);
        // (+0xb4) Online: the same flag 129/17 carries; 00b1bfc0 stores it at member +180.
        bytes.push(u8::from(online.contains(&member.character_guid)));
        for _ in 0..4 {
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for rank in [
        GuildRank::Leader,
        GuildRank::Officer,
        GuildRank::Member,
        GuildRank::Recruit,
    ] {
        let id = rank as u32;
        bytes.extend_from_slice(&id.to_le_bytes()); // role key (the member's rank id)
        bytes.extend_from_slice(&0u32.to_le_bytes()); // role guid low (R, unused)
        bytes.extend_from_slice(&0u32.to_le_bytes()); // role guid high (R, unused)
        bytes.extend_from_slice(&id.to_le_bytes()); // default role id (`ResolveGuildRoleName`)
        bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // no custom name (+0xc == -1)
        bytes.extend_from_slice(&id.to_le_bytes()); // rank number of the member list (+0x10)
    }
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/17 `GuildMemberStatusUpdatePacket` (`00b1c840`): guild guid, member guid, name data,
/// rank id, online flag, status code, then four dwords. `00b1d7d0` switches on the status
/// (`+176`) and `00b1b340` copies the rank (`+168`) and online flag (`+172`) into the member
/// record. The four trailing fields (world/profile fields) are unresolved and zero.
pub fn member_status_message(
    recipient_guid: u64,
    guild_guid: u64,
    member_guid: u64,
    name: &NameData,
    rank: GuildRank,
    online: bool,
    status: u32,
) -> GuildMessage {
    let mut bytes = guild_header(17);
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    bytes.extend_from_slice(&member_guid.to_le_bytes());
    put_name_data(&mut bytes, name);
    bytes.extend_from_slice(&(rank as u32).to_le_bytes());
    bytes.push(u8::from(online));
    bytes.extend_from_slice(&status.to_le_bytes());
    for _ in 0..4 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/24 `GuildInviteNotificationPacket` (`00b1be30` then `00b1d210`): inviter guid,
/// unused pair, guild guid, one dword, unused pair, inviter `NameData`, invitee `NameData`,
/// then the guild name. The first pair is the inviter: `00b1e7e0` checks it against the
/// client ignore list and keys the pop-up; the third pair is the guild the decline carries.
pub fn invite_notification_message(
    recipient_guid: u64,
    inviter_guid: u64,
    guild_guid: u64,
    inviter_name: &NameData,
    guild_name: &str,
) -> GuildMessage {
    let mut bytes = guild_header(24);
    bytes.extend_from_slice(&inviter_guid.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes()); // (R) unused pair
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes()); // (R) unused dword
    bytes.extend_from_slice(&0u64.to_le_bytes()); // (R) unused pair
    put_name_data(&mut bytes, inviter_name);
    put_name_data(&mut bytes, &NameData::default()); // (R) invitee name unused
    put_string(&mut bytes, guild_name);
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/27 `GuildInviteAcceptNotificationPacket` (`00b1d5b0`): one `NameData`.
pub fn invite_accepted_message(recipient_guid: u64, name: &NameData) -> GuildMessage {
    let mut bytes = guild_header(27);
    put_name_data(&mut bytes, name);
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/28 `GuildInviteDeclineNotificationPacket` (`00b1d1b0`): one `NameData` then a boolean
/// that selects the timed-out message (`00b1d6c0`).
pub fn invite_result_message(
    recipient_guid: u64,
    name: &NameData,
    timed_out: bool,
) -> GuildMessage {
    let mut bytes = guild_header(28);
    put_name_data(&mut bytes, name);
    bytes.push(u8::from(timed_out));
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/11 `GuildMotdUpdatePacket` echo (`00b1ab20`): guild guid and the text.
pub fn motd_message(recipient_guid: u64, guild_guid: u64, motd: &str) -> GuildMessage {
    let mut bytes = guild_header(11);
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    put_string(&mut bytes, motd);
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/18 `GuildNameUpdatePacket` (`00b1a9b0`): guild guid and the cached name.
pub fn name_update_message(recipient_guid: u64, guild_guid: u64, name: &str) -> GuildMessage {
    let mut bytes = guild_header(18);
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    put_string(&mut bytes, name);
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/29 `GuildDeleteNotificationPacket` (`00b1ace0`): guild guid and the name.
pub fn disbanded_message(recipient_guid: u64, guild_guid: u64, name: &str) -> GuildMessage {
    let mut bytes = guild_header(29);
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    put_string(&mut bytes, name);
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

/// 129/31 `GuildPlayerStatusUpdatePacket` (`GuildPlayerStatusUpdatePacket__ReadBody`: player
/// pair at +0x10, guild pair at +0x18, one byte at +0x20; handler `00b1ce80`). The viewer looks
/// the player up (`00984960`) and, when the byte is set, binds the guild to that player's
/// name tag through `0096ab60`, which fetches the name with 129/14 (`00b1e960`) on a cache
/// miss; a clear byte removes the tag keyed by that guild pair, so a leave names the guild
/// left. Addressed by session, so it is bytes, not a `GuildMessage`: the recipients are the
/// player's viewers, not guild members.
pub fn player_status_bytes(player_guid: u64, guild_guid: u64, in_guild: bool) -> Vec<u8> {
    let mut bytes = guild_header(31);
    bytes.extend_from_slice(&player_guid.to_le_bytes());
    bytes.extend_from_slice(&guild_guid.to_le_bytes());
    bytes.push(u8::from(in_guild));
    bytes
}

/// The authenticated actor of one family-129 request. The session supplies these; the body
/// never names the actor.
pub struct GuildCaller<'a> {
    pub character_guid: u64,
    pub name: &'a NameData,
    /// Any job at level 15 satisfies the client locale; the host supplies the result (R).
    pub eligible: bool,
    /// Either side of a server-resolved invitation or response ignores the other.
    pub ignored_pair: bool,
}

/// Wire replies for one family-129 action.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GuildOutcome {
    pub messages: Vec<GuildMessage>,
    /// The host also refreshes public name caches for viewers outside the roster.
    pub renamed_guild: Option<u64>,
}

#[derive(Clone, Copy)]
enum GuildAction {
    Promote,
    Demote,
    Remove,
}

/// Family-129 command router: one store, the reconstructed policy and the reply encoders.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuildService {
    store: GuildStore,
    invite_window_ms: u64,
    dirty: bool,
}

impl Default for GuildService {
    fn default() -> Self {
        Self::new(DEFAULT_INVITE_WINDOW_MS)
    }
}

impl GuildService {
    pub fn new(invite_window_ms: u64) -> Self {
        Self {
            store: GuildStore::new(),
            invite_window_ms,
            dirty: false,
        }
    }

    /// Load the server-wide store, or start empty when the file does not exist.
    pub fn load(path: &Path, invite_window_ms: u64) -> io::Result<Self> {
        let store = match GuildStore::load(path) {
            Ok(store) => store,
            Err(error) if error.kind() == io::ErrorKind::NotFound => GuildStore::new(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            store,
            invite_window_ms,
            dirty: false,
        })
    }

    pub fn store(&self) -> &GuildStore {
        &self.store
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Persist after a committed change. A failed write leaves the dirty flag set.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        self.store.save(path)?;
        self.dirty = false;
        Ok(())
    }

    /// Route one client request. `resolve` answers name-to-character lookups for 129/3.
    /// Malformed bodies, forged guild ids and permission failures change nothing.
    pub fn handle(
        &mut self,
        caller: &GuildCaller<'_>,
        resolve: &dyn Fn(&str) -> Option<u64>,
        inner: &[u8],
        now_ms: u64,
    ) -> GuildOutcome {
        let Ok(request) = decode_request(inner) else {
            return GuildOutcome::default();
        };
        self.handle_decoded(caller, resolve, request, now_ms)
    }

    /// Whether this request can produce any reply or state change for `actor`. A false
    /// answer means `handle_decoded` is a silent no-op, so the staged host can skip
    /// cloning (or even touching) a shared store. Kept next to `handle_decoded` so the
    /// two decisions change together.
    pub fn responds_to(&self, actor: u64, request: &GuildRequest) -> bool {
        match request {
            GuildRequest::Create { .. }
            | GuildRequest::PaidRenameCheck { .. }
            | GuildRequest::NameCheck { .. }
            | GuildRequest::NameChange { .. }
            | GuildRequest::NameStatus { .. } => true,
            GuildRequest::Rename { guild_guid, .. } => {
                self.store.guild_guid_for(actor) == Some(*guild_guid)
            }
            // Positions are not bound to the guild service (see `handle_decoded`).
            GuildRequest::MemberLocationRequest { .. } => false,
            // A name tag lookup is answered for any guild that exists.
            GuildRequest::NameRequest { guild_guid } => self.store.guild(*guild_guid).is_some(),
            // A target answer needs a live invitation, whether it accepts, declines or
            // times out.
            GuildRequest::InviteAccept { guild_guid }
            | GuildRequest::InviteDecline { guild_guid }
            | GuildRequest::InviteTimeout { guild_guid } => {
                self.store.pending_inviter(actor, *guild_guid).is_some()
            }
            // Every remaining arm first requires the actor's guild reference.
            _ => self.store.guild_guid_for(actor).is_some(),
        }
    }

    /// Handle one decoded request. Separate from `handle` so the host can decode before
    /// it makes the copy-on-write store mutable; malformed bodies then cost no clone.
    pub fn handle_decoded(
        &mut self,
        caller: &GuildCaller<'_>,
        resolve: &dyn Fn(&str) -> Option<u64>,
        request: GuildRequest,
        now_ms: u64,
    ) -> GuildOutcome {
        let actor = caller.character_guid;
        let mut out = GuildOutcome::default();
        if actor == 0 {
            return out;
        }
        match request {
            GuildRequest::Create { name, .. } => {
                let requested = if name.is_empty() {
                    default_guild_name(caller.name)
                } else {
                    name
                };
                match self
                    .store
                    .create_guild(actor, &requested, caller.name, caller.eligible)
                {
                    Ok(guild_guid) => {
                        self.dirty = true;
                        // The creator is a connected session; the 129/22 roster reads the
                        // live online set for every member row.
                        self.store.mark_online(actor);
                        out.messages.push(can_create_message(actor, false));
                        let guild_name = self.guild_name(guild_guid);
                        out.messages
                            .push(name_update_message(actor, guild_guid, &guild_name));
                        self.push_full_data(&mut out, actor, guild_guid);
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::Delete { guild_guid } => {
                if self.store.guild_guid_for(actor) != Some(guild_guid) {
                    return out;
                }
                let snapshot = self.snapshot(guild_guid);
                let guild_name = self.guild_name(guild_guid);
                match self.store.disband(actor) {
                    Ok(notices) => {
                        self.dirty = true;
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::Invite {
                player_guid,
                guild_guid: claimed,
                player_name,
            } => {
                let Some(guild_guid) = self.store.guild_guid_for(actor) else {
                    return out;
                };
                if claimed != 0 && claimed != guild_guid {
                    return out;
                }
                let target = if player_guid != 0 {
                    Some(player_guid)
                } else {
                    resolve(player_name.trim()).filter(|guid| *guid != 0)
                };
                let Some(target) = target else {
                    push_error(
                        &mut out.messages,
                        actor,
                        GuildError::Client(GuildResultCode::InvitePlayerNotFound),
                    );
                    return out;
                };
                let snapshot = self.snapshot(guild_guid);
                let guild_name = self.guild_name(guild_guid);
                match self.store.invite(
                    actor,
                    guild_guid,
                    target,
                    caller.ignored_pair,
                    false,
                    now_ms,
                    self.invite_window_ms,
                ) {
                    Ok(notices) => out.messages.extend(self.notice_messages(
                        &notices,
                        &snapshot,
                        &guild_name,
                        Some(caller.name),
                    )),
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::Promote {
                first_guid,
                second_guid,
            } => self.manage(
                caller,
                first_guid,
                second_guid,
                GuildAction::Promote,
                &mut out,
            ),
            GuildRequest::Demote {
                first_guid,
                second_guid,
            } => self.manage(
                caller,
                first_guid,
                second_guid,
                GuildAction::Demote,
                &mut out,
            ),
            GuildRequest::Remove {
                first_guid,
                second_guid,
            } => self.manage(
                caller,
                first_guid,
                second_guid,
                GuildAction::Remove,
                &mut out,
            ),
            GuildRequest::Quit { guild_guid } => {
                if self.store.guild_guid_for(actor) != Some(guild_guid) {
                    return out;
                }
                let snapshot = self.snapshot(guild_guid);
                let guild_name = self.guild_name(guild_guid);
                match self.store.leave(actor) {
                    Ok(notices) => {
                        self.dirty = true;
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::InviteAccept { guild_guid } => {
                match self.store.accept_invite(
                    actor,
                    guild_guid,
                    now_ms,
                    caller.ignored_pair,
                    caller.name,
                ) {
                    Ok(notices) => {
                        // A timed-out or ignored accept only touched runtime pending state;
                        // only an actual join is persisted and gets a roster (checklist: apply
                        // deltas, refusals change nothing).
                        let joined = self.store.guild_guid_for(actor) == Some(guild_guid);
                        if joined {
                            self.dirty = true;
                        }
                        let snapshot = self.snapshot(guild_guid);
                        let guild_name = self.guild_name(guild_guid);
                        // The roster goes first: 129/17 for a guild the client has no record of
                        // is dropped (`00b1d7d0`), and with it "You have joined the guild".
                        if joined {
                            self.push_full_data(&mut out, actor, guild_guid);
                        }
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                        // That line also inserts the joiner's row, which the roster already had;
                        // a repeated roster redraws the member list (`00b1ec10`).
                        if joined {
                            self.push_full_data(&mut out, actor, guild_guid);
                        }
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::InviteDecline { guild_guid }
            | GuildRequest::InviteTimeout { guild_guid }
                if caller.ignored_pair =>
            {
                if self.store.pending_inviter(actor, guild_guid).is_some() {
                    self.store.pending_invites.remove(&actor);
                }
            }
            GuildRequest::InviteDecline { guild_guid } => {
                match self.store.decline_invite(actor, guild_guid) {
                    Ok(notices) => {
                        let snapshot = self.snapshot(guild_guid);
                        let guild_name = self.guild_name(guild_guid);
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::InviteTimeout { guild_guid } => {
                match self.store.timeout_invite(actor, guild_guid) {
                    Ok(notices) => {
                        let snapshot = self.snapshot(guild_guid);
                        let guild_name = self.guild_name(guild_guid);
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::Motd { guild_guid, text } => {
                if self.store.guild_guid_for(actor) != Some(guild_guid) {
                    return out;
                }
                let snapshot = self.snapshot(guild_guid);
                let guild_name = self.guild_name(guild_guid);
                match self.store.set_motd(actor, &crate::name_filter::star(&text)) {
                    Ok(notices) => {
                        self.dirty = true;
                        out.messages.extend(self.notice_messages(
                            &notices,
                            &snapshot,
                            &guild_name,
                            Some(caller.name),
                        ));
                    }
                    Err(error) => push_error(&mut out.messages, actor, error),
                }
            }
            GuildRequest::Rename { guild_guid, name, .. } => {
                if let Err(error) = self.rename_guild(actor, guild_guid, &name, &mut out) {
                    push_error(&mut out.messages, actor, error);
                }
            }
            GuildRequest::PaidRenameCheck { guild_guid, name } => {
                out.messages.push(self.store.rename_check(actor, guild_guid, &name));
            }
            GuildRequest::NameCheck { guild_guid, name, token } => {
                out.messages.push(self.store.check_name(actor, guild_guid, name, token));
            }
            GuildRequest::NameChange { guild_guid, name } => {
                self.change_name(actor, guild_guid, name, &mut out);
            }
            GuildRequest::NameStatus { guild_guid } => {
                out.messages.push(self.store.name_status(actor, guild_guid));
            }
            GuildRequest::NameRequest { guild_guid } => {
                // Any existing guild answers: the client asks for the name of a guild it saw
                // on another player's AddPc (`0096ab60` -> `00b1e960`), so the name tag over
                // that player's head needs it. Guild names are public. An unknown guid stays
                // silent, as the reference server does (Sanctuary `GuildNameRequestPacketHandler`).
                if let Some(guild) = self.store.guild(guild_guid) {
                    out.messages
                        .push(name_update_message(actor, guild_guid, &guild.name));
                }
            }
            GuildRequest::MemberLocationRequest { .. } => {
                // (R) Positions are not bound to the guild service; the request is understood
                // and answered with silence, so the client keeps its cached locations.
            }
        }
        // Runtime invite cleanup is a map bound, not part of the request outcome: it runs
        // after the request was answered, so a refusal is decided against the pending rows
        // it found and only runtime state is reclaimed (the persisted store stays clean).
        self.store.expire_invites(now_ms, self.invite_window_ms);
        out
    }

    /// Roster and create-eligibility messages for one world login, then presence notices.
    pub fn login(&mut self, character_guid: u64, name: &NameData, eligible: bool) -> GuildOutcome {
        let mut out = GuildOutcome::default();
        if self.store.set_member_name(character_guid, name) {
            self.dirty = true;
        }
        let Some(guild_guid) = self.store.guild_guid_for(character_guid) else {
            out.messages
                .push(can_create_message(character_guid, eligible));
            return out;
        };
        // Presence must be current before the roster is built: the joining member's own
        // 129/22 row reads the live online set (`00b1bfc0` stores it at member +180).
        let notices = self.store.login(character_guid).unwrap_or_default();
        self.push_full_data(&mut out, character_guid, guild_guid);
        out.messages.push(can_create_message(character_guid, false));
        // 129/17 code 6 tells the joining client which other members are online.
        if let Some(guild) = self.store.guild(guild_guid) {
            for member in guild.members.values() {
                if member.character_guid == character_guid
                    || !self.store.is_online(member.character_guid)
                {
                    continue;
                }
                out.messages.push(member_status_message(
                    character_guid,
                    guild_guid,
                    member.character_guid,
                    &member.name,
                    member.rank,
                    true,
                    6,
                ));
            }
        }
        let snapshot = self.snapshot(guild_guid);
        let guild_name = self.guild_name(guild_guid);
        out.messages
            .extend(self.notice_messages(&notices, &snapshot, &guild_name, None));
        out
    }

    /// Online-off presence notices for the members still connected.
    pub fn logout(&mut self, character_guid: u64) -> GuildOutcome {
        let mut out = GuildOutcome::default();
        let Ok(notices) = self.store.logout(character_guid) else {
            return out;
        };
        let Some(guild_guid) = self.store.guild_guid_for(character_guid) else {
            return out;
        };
        let snapshot = self.snapshot(guild_guid);
        let guild_name = self.guild_name(guild_guid);
        out.messages
            .extend(self.notice_messages(&notices, &snapshot, &guild_name, None));
        out
    }

    fn guild_name(&self, guild_guid: u64) -> String {
        self.store
            .guild(guild_guid)
            .map(|guild| guild.name.clone())
            .unwrap_or_default()
    }

    fn snapshot(&self, guild_guid: u64) -> BTreeMap<u64, (NameData, GuildRank)> {
        self.store
            .guild(guild_guid)
            .map(|guild| {
                guild
                    .members
                    .values()
                    .map(|member| (member.character_guid, (member.name.clone(), member.rank)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 129/4..6 name the guild and the member in an order the client never disambiguates;
    /// accept whichever guid is the guild and treat the other as the member (R).
    fn member_target(&self, actor: u64, first_guid: u64, second_guid: u64) -> Option<u64> {
        let guild_guid = self.store.guild_guid_for(actor)?;
        let candidate = if first_guid == guild_guid {
            second_guid
        } else if second_guid == guild_guid {
            first_guid
        } else if first_guid != 0 {
            first_guid
        } else {
            second_guid
        };
        (candidate != 0).then_some(candidate)
    }

    fn manage(
        &mut self,
        caller: &GuildCaller<'_>,
        first_guid: u64,
        second_guid: u64,
        action: GuildAction,
        out: &mut GuildOutcome,
    ) {
        let actor = caller.character_guid;
        let Some(target) = self.member_target(actor, first_guid, second_guid) else {
            return;
        };
        let Some(guild_guid) = self.store.guild_guid_for(actor) else {
            return;
        };
        let snapshot = self.snapshot(guild_guid);
        let guild_name = self.guild_name(guild_guid);
        let result = match action {
            GuildAction::Promote => self.store.promote(actor, target),
            GuildAction::Demote => self.store.demote(actor, target),
            GuildAction::Remove => self.store.kick(actor, target),
        };
        match result {
            Ok(notices) => {
                self.dirty = true;
                out.messages.extend(self.notice_messages(
                    &notices,
                    &snapshot,
                    &guild_name,
                    Some(caller.name),
                ));
            }
            Err(error) => push_error(&mut out.messages, actor, error),
        }
    }

    fn push_full_data(&self, out: &mut GuildOutcome, recipient_guid: u64, guild_guid: u64) {
        let Some(guild) = self.store.guild(guild_guid) else {
            return;
        };
        out.messages
            .push(full_data_message(recipient_guid, guild, &self.store.online));
    }

    /// Encode typed notices. `actor_name` is the authenticated caller of a decline/timeout
    /// request; those two messages carry the declining member's name (R).
    fn notice_messages(
        &self,
        notices: &[GuildNotice],
        snapshot: &BTreeMap<u64, (NameData, GuildRank)>,
        guild_name: &str,
        actor_name: Option<&NameData>,
    ) -> Vec<GuildMessage> {
        let mut out = Vec::new();
        for notice in notices {
            let recipient = notice.recipient_guid;
            let guild_guid = notice.guild_guid;
            match &notice.kind {
                GuildNoticeKind::InviteReceived { inviter_guid } => {
                    if let Some((name, _)) = snapshot.get(inviter_guid) {
                        out.push(invite_notification_message(
                            recipient,
                            *inviter_guid,
                            guild_guid,
                            name,
                            guild_name,
                        ));
                    }
                }
                GuildNoticeKind::InviteAccepted { member_guid } => {
                    if let Some((name, _)) = snapshot.get(member_guid) {
                        out.push(invite_accepted_message(recipient, name));
                    }
                }
                GuildNoticeKind::InviteDeclined { .. } => out.push(invite_result_message(
                    recipient,
                    actor_name.unwrap_or(&NameData::default()),
                    false,
                )),
                GuildNoticeKind::InviteTimedOut { .. } => out.push(invite_result_message(
                    recipient,
                    actor_name.unwrap_or(&NameData::default()),
                    true,
                )),
                GuildNoticeKind::MemberJoined { member_guid } => {
                    if let Some((name, rank)) = snapshot.get(member_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *member_guid,
                            name,
                            *rank,
                            true,
                            1,
                        ));
                    }
                }
                GuildNoticeKind::MemberLeft { member_guid } => {
                    if let Some((name, rank)) = snapshot.get(member_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *member_guid,
                            name,
                            *rank,
                            false,
                            3,
                        ));
                    }
                }
                GuildNoticeKind::MemberKicked { member_guid } => {
                    if let Some((name, rank)) = snapshot.get(member_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *member_guid,
                            name,
                            *rank,
                            false,
                            2,
                        ));
                    }
                }
                GuildNoticeKind::RankChanged { member_guid, rank } => {
                    if let Some((name, previous)) = snapshot.get(member_guid) {
                        let status = if *rank < *previous { 4 } else { 5 };
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *member_guid,
                            name,
                            *rank,
                            self.store.is_online(*member_guid),
                            status,
                        ));
                    }
                }
                GuildNoticeKind::LeadershipTransferred { from_guid, to_guid } => {
                    if let Some((name, _)) = snapshot.get(to_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *to_guid,
                            name,
                            GuildRank::Leader,
                            self.store.is_online(*to_guid),
                            4,
                        ));
                    }
                    if let Some((name, _)) = snapshot.get(from_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *from_guid,
                            name,
                            GuildRank::Officer,
                            self.store.is_online(*from_guid),
                            5,
                        ));
                    }
                }
                GuildNoticeKind::PresenceChanged {
                    member_guid,
                    online,
                } => {
                    if let Some((name, rank)) = snapshot.get(member_guid) {
                        out.push(member_status_message(
                            recipient,
                            guild_guid,
                            *member_guid,
                            name,
                            *rank,
                            *online,
                            6,
                        ));
                    }
                }
                GuildNoticeKind::MotdChanged { .. } => {
                    let motd = self
                        .store
                        .guild(guild_guid)
                        .map(|guild| guild.motd.clone())
                        .unwrap_or_default();
                    out.push(motd_message(recipient, guild_guid, &motd));
                }
                GuildNoticeKind::Disbanded => {
                    out.push(disbanded_message(recipient, guild_guid, guild_name))
                }
            }
        }
        out
    }
}

fn push_error(messages: &mut Vec<GuildMessage>, recipient_guid: u64, error: GuildError) {
    // Internal refusals (another guild, no pending invite) stay silent so ids cannot be probed.
    if let Some(code) = error.client_code() {
        messages.push(error_message(recipient_guid, code));
    }
}

/// Decode family 129 and the guild-only kind of family 192.
pub fn decode_request(bytes: &[u8]) -> Result<GuildRequest, GuildProtocolError> {
    if bytes.len() > MAX_PACKET_BYTES {
        return Err(GuildProtocolError::InvalidLength);
    }
    if is_guild_name_request(bytes) {
        return rename::decode(bytes);
    }
    let mut reader = Reader { bytes, at: 0 };
    if reader.u16()? != GUILD_FAMILY {
        return Err(GuildProtocolError::InvalidHeader);
    }
    let sub = reader.u16()?;
    let request = match sub {
        // Client writer `00c0f3b0`: three length-prefixed IStrings.
        1 => GuildRequest::Create {
            name: reader.string()?,
            locale: reader.string()?,
            default_name: reader.string()?,
        },
        // Client writer `00c0f4e0`: one 8-byte guild GUID.
        2 => GuildRequest::Delete {
            guild_guid: reader.u64()?,
        },
        // Client writer `00c0f830`: the player (+0x10), the guild (+0x18), then the name. The
        // script binding `00c10330` stores its first argument, the guild, at +0x18.
        3 => GuildRequest::Invite {
            player_guid: reader.u64()?,
            guild_guid: reader.u64()?,
            player_name: reader.string()?,
        },
        // Writers `00c0fba0`, `00c0fcc0`, `00c0f960`: two 8-byte GUIDs.
        4 => GuildRequest::Promote {
            first_guid: reader.u64()?,
            second_guid: reader.u64()?,
        },
        5 => GuildRequest::Demote {
            first_guid: reader.u64()?,
            second_guid: reader.u64()?,
        },
        6 => GuildRequest::Remove {
            first_guid: reader.u64()?,
            second_guid: reader.u64()?,
        },
        // Client writer `00c0fa80`: one 8-byte guild GUID.
        7 => GuildRequest::Quit {
            guild_guid: reader.u64()?,
        },
        // Client responders `00a0f1d0`, `00a0f130`, `00a0f290`: one 8-byte GUID.
        8 => GuildRequest::InviteAccept {
            guild_guid: reader.u64()?,
        },
        9 => GuildRequest::InviteDecline {
            guild_guid: reader.u64()?,
        },
        10 => GuildRequest::InviteTimeout {
            guild_guid: reader.u64()?,
        },
        // Client writer `00c0f710`: guild GUID followed by an IString.
        11 => GuildRequest::Motd {
            guild_guid: reader.u64()?,
            text: reader.string()?,
        },
        // Client writer `00c0f600` delegates to `00c0eef0`: GUID, two IStrings, flag byte.
        13 => GuildRequest::Rename {
            guild_guid: reader.u64()?,
            name: reader.string()?,
            locale: reader.string()?,
            non_china: reader.flag()?,
        },
        // Client reader/writer path `00b1e960` constructs the request from one GUID pair.
        14 => GuildRequest::NameRequest {
            guild_guid: reader.u64()?,
        },
        // Client sender `00b1e600`; helper `00b1d280` writes a u32 count and u64 GUID array.
        15 => {
            let guild_guid = reader.u64()?;
            let count = reader.u32()? as usize;
            if count > 4096 {
                return Err(GuildProtocolError::InvalidLength);
            }
            let mut character_guids = Vec::with_capacity(count);
            for _ in 0..count {
                character_guids.push(reader.u64()?);
            }
            GuildRequest::MemberLocationRequest {
                guild_guid,
                character_guids,
            }
        }
        // Client constructor `00a16c50` stores GUID plus IString for sub-opcode 16.
        16 => GuildRequest::PaidRenameCheck {
            guild_guid: reader.u64()?,
            name: reader.string()?,
        },
        other => return Err(GuildProtocolError::UnsupportedSubOpcode(other)),
    };
    reader.finish()?;
    Ok(request)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GuildRequest {
    Create {
        name: String,
        locale: String,
        default_name: String,
    },
    Delete {
        guild_guid: u64,
    },
    /// The player GUID is 0 when the player typed a name.
    Invite {
        player_guid: u64,
        guild_guid: u64,
        player_name: String,
    },
    Promote {
        first_guid: u64,
        second_guid: u64,
    },
    Demote {
        first_guid: u64,
        second_guid: u64,
    },
    Remove {
        first_guid: u64,
        second_guid: u64,
    },
    Quit {
        guild_guid: u64,
    },
    InviteAccept {
        guild_guid: u64,
    },
    InviteDecline {
        guild_guid: u64,
    },
    InviteTimeout {
        guild_guid: u64,
    },
    Motd {
        guild_guid: u64,
        text: String,
    },
    Rename {
        guild_guid: u64,
        name: String,
        locale: String,
        non_china: u8,
    },
    NameRequest {
        guild_guid: u64,
    },
    MemberLocationRequest {
        guild_guid: u64,
        character_guids: Vec<u64>,
    },
    PaidRenameCheck {
        guild_guid: u64,
        name: String,
    },
    NameCheck {
        guild_guid: u64,
        name: NameData,
        token: bool,
    },
    NameChange {
        guild_guid: u64,
        name: NameData,
    },
    NameStatus {
        guild_guid: u64,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuildProtocolError {
    InvalidHeader,
    InvalidLength,
    InvalidUtf8,
    Truncated,
    TrailingBytes,
    UnsupportedSubOpcode(u16),
}

/// Family-129/23 carries one localized error key (`GuildErrorPacket`, `00b1cd30`).
pub fn error_message(recipient_guid: u64, code: GuildResultCode) -> GuildMessage {
    let mut bytes = vec![GUILD_FAMILY as u8, (GUILD_FAMILY >> 8) as u8, 23, 0];
    put_string(&mut bytes, code.client_key());
    GuildMessage {
        recipient_guid,
        bytes,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuildMessage {
    pub recipient_guid: u64,
    /// Family payload before the gateway tunnel envelope.
    pub bytes: Vec<u8>,
}

fn normalize_guild_name(name: &str) -> Option<&str> {
    // (R) Local rule: 3-32 letters/digits/spaces/hyphens/apostrophes, trimmed, no repeated spaces.
    let name = name.trim();
    let count = name.chars().count();
    if !(3..=MAX_GUILD_NAME_CHARS).contains(&count) || name.len() > 96 {
        return None;
    }
    let mut previous_space = false;
    for (index, ch) in name.chars().enumerate() {
        let valid = ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '\'');
        if !valid || ch.is_control() || (ch == ' ' && (index == 0 || previous_space)) {
            return None;
        }
        previous_space = ch == ' ';
    }
    if previous_space {
        return None;
    }
    Some(name)
}

fn invalid_data(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A member who joined another guild after being invited must not consume that stale
    /// invitation when the late accept is refused (checklist 1).
    #[test]
    fn refused_accept_keeps_the_pending_invite() {
        let member = |text: &str| NameData::new(text, "");
        let mut store = GuildStore::new();
        let invited_guild = store
            .create_guild(1, "Guild-A", &member("A"), true)
            .unwrap();
        let joined_guild = store
            .create_guild(3, "Guild-B", &member("C"), true)
            .unwrap();
        store
            .invite(1, invited_guild, 2, false, false, 0, 60_000)
            .unwrap();
        store.character_refs.insert(
            2,
            CharacterGuildRef {
                character_guid: 2,
                guild_guid: joined_guild,
            },
        );
        store.guilds.get_mut(&joined_guild).unwrap().members.insert(
            2,
            GuildMember {
                character_guid: 2,
                rank: GuildRank::Recruit,
                name: member("B"),
            },
        );
        let pending = *store.pending_invites.get(&2).unwrap();
        let refused = store.accept_invite(2, invited_guild, 1, false, &member("B"));
        assert_eq!(
            refused,
            Err(GuildError::Client(GuildResultCode::InviteeInMaxGuilds))
        );
        assert_eq!(store.pending_invites.get(&2).copied(), Some(pending));
    }
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as i32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, len: usize) -> Result<&[u8], GuildProtocolError> {
        let end = self
            .at
            .checked_add(len)
            .ok_or(GuildProtocolError::InvalidLength)?;
        if end > self.bytes.len() {
            return Err(GuildProtocolError::Truncated);
        }
        let value = &self.bytes[self.at..end];
        self.at = end;
        Ok(value)
    }

    fn u8(&mut self) -> Result<u8, GuildProtocolError> {
        Ok(self.take(1)?[0])
    }

    fn flag(&mut self) -> Result<u8, GuildProtocolError> {
        match self.u8()? {
            value @ 0..=1 => Ok(value),
            _ => Err(GuildProtocolError::InvalidHeader),
        }
    }

    fn u16(&mut self) -> Result<u16, GuildProtocolError> {
        crate::le::u16(self.take(2)?, 0).ok_or(GuildProtocolError::Truncated)
    }

    fn u32(&mut self) -> Result<u32, GuildProtocolError> {
        crate::le::u32(self.take(4)?, 0).ok_or(GuildProtocolError::Truncated)
    }

    fn u64(&mut self) -> Result<u64, GuildProtocolError> {
        crate::le::u64(self.take(8)?, 0).ok_or(GuildProtocolError::Truncated)
    }

    fn string(&mut self) -> Result<String, GuildProtocolError> {
        let len = crate::le::i32(self.take(4)?, 0).ok_or(GuildProtocolError::Truncated)?;
        if !(0..=MAX_WIRE_STRING_BYTES as i32).contains(&len) {
            return Err(GuildProtocolError::InvalidLength);
        }
        String::from_utf8(self.take(len as usize)?.to_vec())
            .map_err(|_| GuildProtocolError::InvalidUtf8)
    }

    fn finish(self) -> Result<(), GuildProtocolError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(GuildProtocolError::TrailingBytes)
        }
    }
}
