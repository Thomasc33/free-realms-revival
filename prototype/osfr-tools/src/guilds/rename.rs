//! Guild naming: 129/13 is a direct request. The Social window instead asks 129/16;
//! a successful 129/30 starts a kind-3 name check (`00a21a50`), not a completed rename.

use super::{
    GuildError, GuildMessage, GuildOutcome, GuildProtocolError, GuildRank, GuildRequest,
    GuildResultCode, GuildService, GuildStore, NameData, Reader, full_data_message, guild_header,
    name_update_message, put_name_data, put_string,
};

/// Header-only classifier for the shared action budget and application router. Never take
/// character, pet or house requests from their handlers. The decoder checks the entire body.
pub fn is_guild_name_request(bytes: &[u8]) -> bool {
    matches!(bytes, [192, 0, 1 | 3 | 5, 0, 3, 0, 0, 0, ..])
}

/// `00a1cd80`/`00a1ce30`: kind, handle, NameData (`00a0e8f0`), check-only byte.
/// `00a1ba70` writes only kind and handle for the status request.
pub(super) fn decode(bytes: &[u8]) -> Result<GuildRequest, GuildProtocolError> {
    let mut reader = Reader { bytes, at: 8 };
    let guild_guid = reader.u64()?;
    if bytes[2] == 5 {
        reader.finish()?;
        return Ok(GuildRequest::NameStatus { guild_guid });
    }
    let name = NameData {
        fields: [reader.u32()? as i32, reader.u32()? as i32, reader.u32()? as i32],
        first: reader.string()?,
        last: reader.string()?,
    };
    if !name.is_valid() {
        return Err(GuildProtocolError::InvalidLength);
    }
    let request = if bytes[2] == 1 {
        GuildRequest::NameCheck {
            guild_guid,
            name,
            token: reader.flag()? != 0,
        }
    } else {
        GuildRequest::NameChange { guild_guid, name }
    };
    reader.finish()?;
    Ok(request)
}

// The native kind-3 builders normally put the whole name in the first string (`00a16990`,
// `00a16ad0`). A two-part submission must check and commit the same combined value.
fn candidate(name: &NameData) -> std::borrow::Cow<'_, str> {
    if name.last.is_empty() {
        std::borrow::Cow::Borrowed(&name.first)
    } else {
        std::borrow::Cow::Owned(name.display_name())
    }
}

/// The two readers have different field orders (`00a18db0` vs `00a18e50`/`00a18ef0`).
fn name_reply(actor: u64, guild: u64, sub: u8, name: &NameData, result: i32) -> GuildMessage {
    GuildMessage { recipient_guid: actor, bytes: name_body(3, guild, sub, name, result) }
}

fn name_body(kind: u32, handle: u64, sub: u8, name: &NameData, result: i32) -> Vec<u8> {
    let mut bytes = vec![192, 0, sub, 0];
    if sub != 2 {
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&handle.to_le_bytes());
    }
    put_name_data(&mut bytes, name);
    bytes.extend_from_slice(&result.to_le_bytes());
    if sub == 2 {
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&handle.to_le_bytes());
    }
    bytes
}

/// `CheckNameResponse.ServiceUnavailable` in `00a20f30`.
const NAME_UNAVAILABLE: i32 = 6;

/// The paid name change of a character, pet or house (kinds 0 to 2), which this server does not
/// sell: the window hears "no token" when it opens and "service unavailable" when a name is
/// entered (`00a20f30`, results -5 and 6), so it never waits. `true` when a name was entered.
pub fn refuse_name_request(bytes: &[u8]) -> Option<(Vec<u8>, bool)> {
    let [192, 0, sub @ (1 | 3), 0, kind @ 0..=2, 0, 0, 0, ..] = *bytes else {
        return None;
    };
    let mut as_guild = bytes.to_vec();
    as_guild[4] = 3;
    let (name, handle, token) = match decode(&as_guild).ok()? {
        GuildRequest::NameCheck { guild_guid, name, token } => (name, guild_guid, token),
        GuildRequest::NameChange { guild_guid, name } => (name, guild_guid, false),
        _ => return None,
    };
    let (reply, result) = match (sub, token) {
        (1, true) => (2, -5),
        (1, false) => (2, NAME_UNAVAILABLE),
        _ => (4, 2),
    };
    Some((name_body(u32::from(kind), handle, reply, &name, result), !token))
}

/// After a refused order the window only raises an alert and keeps "Processing" up
/// (`PaidNameChange.OnOrderResponse`). A refused name check ends it: `CheckNameResponse` calls
/// the movie's `deniedUniqueName`, which shows the message and turns both buttons on again.
pub fn end_name_purchase() -> Vec<u8> {
    let name = NameData { fields: [0; 3], first: String::new(), last: String::new() };
    name_body(0, 0, 2, &name, NAME_UNAVAILABLE)
}

impl GuildStore {
    fn require_leader(&self, actor: u64, guild_guid: u64) -> Result<(), GuildError> {
        if self.guild_guid_for(actor) != Some(guild_guid) {
            return Err(GuildError::DifferentGuild);
        }
        let member = self.guild(guild_guid).and_then(|guild| guild.members.get(&actor));
        if !member.is_some_and(|member| member.rank == GuildRank::Leader) {
            return Err(GuildError::Client(GuildResultCode::CantRenameAtThisTime));
        }
        Ok(())
    }

    fn proposed_name<'a>(
        &self,
        actor: u64,
        guild: u64,
        name: &'a str,
    ) -> Result<&'a str, GuildError> {
        self.require_leader(actor, guild)?;
        // English custom-name prompt 401476: letters, spaces, hyphens and apostrophes.
        // Do not narrow the set of existing guild names that the store can load.
        if !name.chars().all(|c| c.is_ascii_alphabetic() || matches!(c, ' ' | '-' | '\'')) {
            return Err(GuildError::Client(GuildResultCode::NameNotValid));
        }
        self.available_name(name, Some(guild))
    }

    pub(super) fn rename_check(&self, actor: u64, guild: u64, name: &str) -> GuildMessage {
        // `00b1a900` reads the name and dword; `00a21a50` maps these to check outcomes.
        let result: i32 = match self.proposed_name(actor, guild, name) {
            Ok(_) => 5,
            Err(GuildError::Client(GuildResultCode::NameNotValid)) => 2,
            Err(GuildError::Client(GuildResultCode::NameAlreadyExists)) => 3,
            Err(_) => 1,
        };
        let mut bytes = guild_header(30);
        bytes.extend_from_slice(&guild.to_le_bytes());
        put_string(&mut bytes, name.trim());
        bytes.extend_from_slice(&result.to_le_bytes());
        GuildMessage { recipient_guid: actor, bytes }
    }

    pub(super) fn check_name(
        &self,
        actor: u64,
        guild: u64,
        name: NameData,
        token: bool,
    ) -> GuildMessage {
        // `00a20f30`: MissingItem is a token query result, not name approval. No guild
        // rename credits are issued by this store. Never infer one from a client flag.
        let result = if token {
            -5
        } else {
            match self.proposed_name(actor, guild, &candidate(&name)) {
                Ok(_) => 1,
                Err(GuildError::Client(GuildResultCode::NameAlreadyExists)) => 2,
                Err(GuildError::Client(GuildResultCode::NameNotValid)) => 4,
                Err(_) => -9,
            }
        };
        name_reply(actor, guild, 2, &name, result)
    }

    pub(super) fn name_status(&self, actor: u64, guild: u64) -> GuildMessage {
        // (R) No outstanding review after a synchronous commit. `00a19fc0`: None / Rejected.
        let status = if self.require_leader(actor, guild).is_ok() { 6 } else { 2 };
        name_reply(actor, guild, 6, &NameData::default(), status)
    }
}

impl GuildService {
    pub(super) fn change_name(
        &mut self,
        actor: u64,
        guild: u64,
        name: NameData,
        out: &mut GuildOutcome,
    ) {
        // The check reserves nothing: revalidate ownership, rank and conflicts at commit.
        let accepted = self.rename_guild(actor, guild, &candidate(&name), out).is_ok();
        // `00a16e30`: Pending/Error; `00a19fc0`: Success/Rejected. The gateway publishes
        // these only after the staged guild file has been replaced.
        let result = if accepted { 1 } else { 2 };
        out.messages.push(name_reply(actor, guild, 4, &name, result));
        out.messages.push(name_reply(actor, guild, 6, &name, result));
    }

    pub(super) fn rename_guild(
        &mut self,
        actor: u64,
        guild_guid: u64,
        requested: &str,
        out: &mut GuildOutcome,
    ) -> Result<(), GuildError> {
        let name = self.store.proposed_name(actor, guild_guid, requested)?;
        let guild = self.store.guilds.get_mut(&guild_guid).ok_or(GuildError::GuildNotFound)?;
        let update = name_update_message(actor, guild_guid, name);
        if guild.name == name {
            // A retried request need not rewrite the file or rebroadcast the whole roster.
            out.messages.push(update);
            return Ok(());
        }
        name.clone_into(&mut guild.name);
        self.dirty = true;
        out.renamed_guild = Some(guild_guid);
        // 129/18 updates the public cache. 129/22 replaces the guild window record including
        // MOTD, ranks and current online flags. Encode once, with no join/leave side effects.
        let roster = full_data_message(actor, guild, &self.store.online);
        for &recipient_guid in guild.members.keys() {
            if recipient_guid != actor && self.store.online.contains(&recipient_guid) {
                for packet in [&update, &roster] {
                    out.messages.push(GuildMessage { recipient_guid, bytes: packet.bytes.clone() });
                }
            }
        }
        out.messages.extend([update, roster]);
        Ok(())
    }
}
