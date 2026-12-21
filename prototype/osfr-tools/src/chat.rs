//! The original client's chat request and system-message wire shapes.
//! Protocol fields: supplied ChatSystem and pinned Sanctuary PacketChat.
use std::io;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid chat packet")
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let end = self.at.checked_add(count).ok_or_else(bad)?;
        let part = self.bytes.get(self.at..end).ok_or_else(bad)?;
        self.at = end;
        Ok(part)
    }
    fn string(&mut self, limit: usize) -> io::Result<&'a str> {
        let count = u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize;
        if count > limit {
            return Err(bad());
        }
        std::str::from_utf8(self.take(count)?).map_err(|_| bad())
    }
    fn name(&mut self) -> io::Result<()> {
        self.take(12)?;
        self.string(128)?;
        self.string(128)?;
        Ok(())
    }
}

/// Return text only. The caller's selected session supplies command identity;
/// client-supplied sender/recipient GUIDs and names never select a character.
pub fn request(inner: &[u8], _guid: u64) -> io::Result<Option<String>> {
    if !inner.starts_with(&[15, 0, 1, 0]) {
        return Ok(None);
    }
    let mut r = Reader {
        bytes: inner,
        at: 4,
    };
    let channel = u16::from_le_bytes(r.take(2)?.try_into().unwrap());
    if channel > 10 {
        return Err(bad());
    }
    // Actual local-chat requests contain either zero or unrelated nonzero
    // GUIDs. Consume both advisory fields; never use them as authority.
    r.take(16)?;
    r.name()?;
    r.name()?;
    let message = r.string(2048)?.to_owned();
    r.take(16 + 8 + 4)?;
    if channel == 8 {
        r.take(4)?;
    }
    if r.at != inner.len() {
        return Err(bad());
    }
    // L072: the referee panel's `!give`, `!godmode` and `!mod` are realm commands under the same
    // role gate.
    Ok(Some(crate::gm_panel::alias(&message).unwrap_or(message)))
}

/// A client local-chat request (15/1) carrying `text`, as the client sends it;
/// tooling uses it to run developer commands through the normal path.
pub fn local_request(text: &str) -> Vec<u8> {
    let mut packet = vec![15, 0, 1, 0, 0, 0];
    packet.extend(1_u64.to_le_bytes());
    packet.extend(0_u64.to_le_bytes());
    for _ in 0..2 {
        packet.extend([0; 12]);
        packet.extend(0_u32.to_le_bytes());
        packet.extend(0_u32.to_le_bytes());
    }
    packet.extend((text.len() as u32).to_le_bytes());
    packet.extend(text.as_bytes());
    packet.extend([0; 28]);
    packet
}

/// T900: 15/2 `ChatPacketEnterArea`, 8 bytes: reader `0x00b10580` (header `0x00b0f550` takes two
/// `u16`) reads one `u32`, which display path `0x00b10250` looks up in the locale and binds to
/// the `[*area*]` of `EnteringChatArea` ("Now entering [*area*].").
pub fn enter_area(name_string_id: u32) -> Vec<u8> {
    let mut packet = vec![15, 0, 2, 0];
    packet.extend(name_string_id.to_le_bytes());
    packet
}

fn escaped(message: &str) -> String {
    message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn system(message: &str) -> Vec<u8> {
    let escaped = escaped(message);
    let mut packet = vec![15, 0, 3, 0];
    packet.extend_from_slice(&(escaped.len() as u32).to_le_bytes());
    packet.extend_from_slice(escaped.as_bytes());
    packet.push(1);
    packet
}

/// The text of a [`system`] packet, unescaped; `None` for any other packet.
pub fn system_text(packet: &[u8]) -> Option<String> {
    let body = packet.strip_prefix(&[15, 0, 3, 0][..])?;
    let size = u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize;
    let text = std::str::from_utf8(body.get(4..4usize.checked_add(size)?)?).ok()?;
    Some(text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// rc-0136 F4: 77/2 `BroadcastPacketZone`, a line on the player's screen that the client also
/// prints in chat. Reader `maybe_ReadRecordI16I16StrU32` (`0x008fb0a0`): two u16, a NameData
/// (`0x008e7290`: three i32, then first and last name strings), the message string, then an i32
/// text id used only when the message is empty. `HandleBroadcastPacket` (`0x009174c0`) formats a
/// nameless one with `SystemZoneBroadcastFormat` (locale 6953, `[*message*]`) and calls
/// `NotificationErrorOrAlert` (`0x009023f0`) with both flags set: Lua
/// `NotificationHandler:AlertMessage` shows it on screen, and `maybe_BaseClient__PrintLineColored`
/// (`0x009020c0`, Lua `OnPrint` -> ChatLog) prints it in chat. Sanctuary sends the same packet for
/// zone announcements.
pub fn broadcast(message: &str) -> Vec<u8> {
    let escaped = escaped(message);
    let mut packet = vec![77, 0, 2, 0];
    packet.extend([0; 12 + 4 + 4]);
    packet.extend_from_slice(&(escaped.len() as u32).to_le_bytes());
    packet.extend_from_slice(escaped.as_bytes());
    packet.extend(0_i32.to_le_bytes());
    packet
}

/// The text of a [`broadcast`] packet, for readers and tests; `None` for any other packet.
pub fn broadcast_text(packet: &[u8]) -> Option<String> {
    let body = packet.strip_prefix(&[77, 0, 2, 0][..])?.get(20..)?;
    let length = usize::try_from(crate::le::u32(body, 0)?).ok()?;
    let text = body.get(4..4_usize.checked_add(length)?)?;
    Some(String::from_utf8_lossy(text).into_owned())
}

/// 15/4 ChatPacketFromStringId, 43 bytes, client reader 0x00b0f680 (header 0x00b0f550 reads the
/// two u16): speaker u64, string id i32, three bool bytes, colour i32, two u64, elapsed i32. The
/// dispatcher (0x00b14350) tests the first bool at 0x00b14db5: zero is the `WorldSay` path
/// (0x009012b0), nonzero an emote (0x00b0e190), so a speech line must send it clear. The second
/// bool is `OnReceiveSay`'s chat-logged argument (R, set).
pub fn string_say(speaker: u64, string_id: i32) -> Vec<u8> {
    actor_say(speaker, string_id, None)
}

/// PacketShowSystemMessage (103). Reader 008d5d20; dispatcher 009471a0 resolves
/// the localized line and passes it to 008edba0 without an actor's name.
pub(crate) fn notice(string_id: i32, style: i32) -> Vec<u8> {
    let mut packet = Vec::with_capacity(14);
    packet.extend(103_u16.to_le_bytes());
    packet.extend(string_id.to_le_bytes());
    packet.extend(0_i32.to_le_bytes()); // ImageSetId, no icon
    packet.extend(style.to_le_bytes()); // 0089b950: 0 red, 1 green, 3 yellow
    packet
}

/// With the third flag set, the same 15/4 also queues "speaker: line" on the HUD.
/// IDA 0x00b14350: colour 3 is 0x00FF00; 0x00a94900 sends `SystemMessage`.
pub(crate) fn actor_say(speaker: u64, string_id: i32, hud_colour: Option<i32>) -> Vec<u8> {
    let mut packet = Vec::with_capacity(43);
    packet.extend([15, 0, 4, 0]);
    packet.extend(speaker.to_le_bytes());
    packet.extend(string_id.to_le_bytes());
    packet.extend([0, 1, u8::from(hud_colour.is_some())]);
    packet.extend(hud_colour.unwrap_or_default().to_le_bytes());
    packet.extend([0; 8 + 8 + 4]);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;
    /// rc-0136 F4: golden bytes against `0x008fb0a0`: header, an empty NameData, the escaped
    /// message, text id 0; the reader helper gives the text back.
    #[test]
    fn broadcast_follows_the_zone_broadcast_reader() {
        let packet = broadcast("Hi <all>");
        let mut expected = vec![77, 0, 2, 0];
        expected.extend([0; 20]);
        expected.extend(14_u32.to_le_bytes());
        expected.extend(b"Hi &lt;all&gt;");
        expected.extend([0; 4]);
        assert_eq!(packet, expected);
        assert_eq!(broadcast_text(&packet).as_deref(), Some("Hi &lt;all&gt;"));
        assert_eq!(broadcast_text(&system("Hi")), None);
        assert_eq!(broadcast_text(&packet[..30]), None, "a short packet has no text");
    }

    /// Golden bytes against the reader's layout; the first flag decides say versus emote.
    #[test]
    fn string_say_follows_the_reader_layout() {
        let packet = string_say(0x0102_0304_0506_0708, 432_431);
        let mut expected = vec![15, 0, 4, 0, 8, 7, 6, 5, 4, 3, 2, 1];
        expected.extend(432_431_i32.to_le_bytes());
        expected.extend([0, 1, 0]);
        expected.extend([0; 24]);
        assert_eq!((packet.len(), &packet), (43, &expected));
        assert_eq!(packet[16], 0, "a != 0 would route to the emote reader");
    }
    fn example() -> Vec<u8> {
        let mut p = vec![15, 0, 1, 0, 0, 0];
        p.extend(1u64.to_le_bytes());
        p.extend(0u64.to_le_bytes());
        for _ in 0..2 {
            p.extend([0; 12]);
            p.extend(0u32.to_le_bytes());
            p.extend(0u32.to_le_bytes());
        }
        p.extend(10u32.to_le_bytes());
        p.extend(b"realm help");
        p.extend([0; 28]);
        p
    }
    #[test]
    fn original_shape_is_consumed_and_session_supplies_identity() {
        let p = example();
        assert_eq!(request(&p, 1).unwrap().as_deref(), Some("realm help"));
        assert_eq!(request(&p, 2).unwrap().as_deref(), Some("realm help"));
        for n in 4..p.len() {
            assert!(request(&p[..n], 1).is_err());
        }
        let mut extra = p;
        extra.push(0);
        assert!(request(&extra, 1).is_err());
    }
    #[test]
    fn feedback_escapes_game_markup() {
        let p = system("<loot>&");
        assert_eq!(&p[8..p.len() - 1], b"&lt;loot&gt;&amp;");
        assert_eq!(p[p.len() - 1], 1);
    }
    #[test]
    fn actual_client_advisory_guids_do_not_select_command_identity() {
        // Synthetic reconstruction of the observed shape: empty name records,
        // GUID0, vectorW1 and language2. No captured player text is embedded.
        let mut p = example();
        p[6..14].copy_from_slice(&0u64.to_le_bytes());
        let tail = p.len() - 28;
        p[tail + 12..tail + 16].copy_from_slice(&1f32.to_le_bytes());
        p[tail + 24..tail + 28].copy_from_slice(&2i32.to_le_bytes());
        assert_eq!(request(&p, 1).unwrap().as_deref(), Some("realm help"));
        assert_eq!(request(&p, 9876).unwrap().as_deref(), Some("realm help"));
        // A later real request had unrelated nonzero sender AND recipient.
        // Synthetic values exercise that shape without retaining raw IDs.
        p[6..14].copy_from_slice(&0xdead_beef_1234_5678u64.to_le_bytes());
        p[14..22].copy_from_slice(&0x1234_5678_dead_beefu64.to_le_bytes());
        assert_eq!(request(&p, 1).unwrap().as_deref(), Some("realm help"));
        p[6..14].fill(0);
        for n in 4..p.len() {
            assert!(request(&p[..n], 1).is_err());
        }
        p.push(0);
        assert!(request(&p, 1).is_err());
    }
}
