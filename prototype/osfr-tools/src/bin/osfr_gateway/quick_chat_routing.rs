//! What a player says: a quick-chat row, or typed text. A row returns a local action only after it
//! was authorized and encoded.
use super::*;
use osfr_tools::chat;

/// (R) The original's wording is unknown.
pub(super) const REPEAT_NOTICE: &str =
    "That is too much like what you just said, so it was not sent. Wait a moment and try again.";

impl Session {
    pub(super) fn route_quick_chat(
        &self,
        inner: &[u8],
        world: &SharedWorld,
    ) -> (Vec<Delivery>, Option<u32>) {
        if let Some(refusal) = moderation::muted_chat(self, inner) {
            return (refusal, None);
        }
        let request = match social_chat::decode_quick_chat_request(inner, &self.quick_chat) {
            Ok(request) => request,
            Err(error) => return (chat_error_delivery(error, self.id), None),
        };
        let phrase_id = match &request {
            QuickChatRequest::Channel { phrase_id, .. }
            | QuickChatRequest::Tell { phrase_id, .. } => *phrase_id,
        };
        // (R) Animated phrases follow the recovered emote restrictions; a refusal
        // is a silent drop, like the client's disabled emotes button.
        if self
            .quick_chat
            .authorize_emote(phrase_id, self.emote)
            .is_err()
        {
            return (Vec::new(), None);
        }
        let channel = match &request {
            QuickChatRequest::Channel { channel, .. } => *channel,
            QuickChatRequest::Tell { .. } => social_chat::ChatChannel::Tell,
        };
        let sessions = world.chat_candidates(self.id, channel);
        let ignores = world.social.chat_ignore_lists();
        let recipients = match social_chat::resolve_quick_chat_recipients(
            &request, self.id.0, &sessions, &ignores,
        ) {
            Ok(recipients) => recipients,
            Err(error) => return (chat_error_delivery(error, self.id), None),
        };
        // W173: drop listeners that switched this channel off (never the sender's echo).
        let recipients = world
            .chat_settings
            .listeners(channel, self.id.0, &sessions, recipients);
        let Some(sender) = world.chat_session(self.id) else {
            return (Vec::new(), None);
        };
        let encoded = match &request {
            QuickChatRequest::Tell {
                phrase_id,
                target_name,
            } => social_chat::encode_quick_chat_tell(
                &self.quick_chat,
                *phrase_id,
                sender.character_guid,
                &sender.name,
                target_name,
            ),
            QuickChatRequest::Channel {
                phrase_id,
                channel,
                guild_guid,
            } => social_chat::encode_quick_chat_channel(
                &self.quick_chat,
                *phrase_id,
                *channel,
                sender.character_guid,
                &sender.name,
                *guild_guid,
            ),
        };
        let Ok(bytes) = encoded else {
            return (Vec::new(), None);
        };
        world_event_routing::realm_routing::noise(world, self.character_guid, channel);
        // Whispers, remote channels and unanimated phrases are not local actions.
        let action = (channel == social_chat::ChatChannel::Say && self.quick_chat.is_animated(phrase_id))
            .then_some(phrase_id as u32);
        let deliveries = recipients
            .into_iter()
            .map(|id| Delivery {
                recipient: SessionId(id),
                bytes: wrap_application(&bytes),
            })
            .collect();
        (deliveries, action)
    }

    pub(super) fn route_typed_chat(&mut self, inner: &[u8], world: &mut SharedWorld) -> Vec<Delivery> {
        let request = match social_chat::parse_client_chat(inner) {
            Ok(request) => request,
            Err(error) => return chat_error_delivery(error, self.id),
        };
        if self
            .chat_permissions
            .authorize_free_text(&request.message)
            .is_err()
        {
            return Vec::new();
        }
        let now_ms = self.session_start.elapsed().as_millis() as u64;
        if !self.spam_gate.allow(now_ms, &request.message) {
            let told = self.spam_gate.take_repeat_notice().then(|| Delivery {
                recipient: self.id,
                bytes: wrap_application(&chat::system(REPEAT_NOTICE)),
            });
            return told.into_iter().collect();
        }
        let sessions = world.chat_candidates(self.id, request.channel);
        let ignores = world.social.chat_ignore_lists();
        let recipients =
            match social_chat::resolve_recipients(&request, self.id.0, &sessions, &ignores) {
                Ok(recipients) => recipients,
                Err(error) => return chat_error_delivery(error, self.id),
            };
        let Some(sender) = world.chat_session(self.id) else {
            return Vec::new();
        };
        // W173: drop listeners that switched this channel off (never the sender's echo).
        let recipients =
            world
                .chat_settings
                .listeners(request.channel, self.id.0, &sessions, recipients);
        let target = recipients
            .first()
            .and_then(|id| sessions.iter().find(|session| session.session_id == *id));
        let Ok(mut packet) = social_chat::server_chat_message(&request, &sender, target) else {
            return Vec::new();
        };
        report_routing::heard(world, self.account_guid, &sender, request.channel, &request.message, &recipients);
        // Everyone gets it starred; a report keeps what was written.
        packet.message = osfr_tools::name_filter::star(&packet.message);
        let Ok(bytes) = social_chat::encode_packet_chat(&packet) else {
            return Vec::new();
        };
        world_event_routing::realm_routing::noise(world, self.character_guid, request.channel);
        recipients
            .into_iter()
            .map(|id| Delivery {
                recipient: SessionId(id),
                bytes: wrap_application(&bytes),
            })
            .collect()
    }
}
