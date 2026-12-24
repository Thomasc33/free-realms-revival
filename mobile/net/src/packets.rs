//! What the server's messages say, for a client that draws them. Layouts are the server's own
//! writers and readers in `osfr_tools`, which cite the original client. Nothing here trusts the
//! bytes: a message that does not parse is handed on raw.
use osfr_tools::{
    chat, social_chat,
    startup_world::{NpcAttachment, parse_add_npc},
    world_text::locale_text,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A zone begins. Every actor known so far is gone.
    Zone(Zone),
    /// The server put the player here: entering a zone, a teleport or a correction. The player's
    /// own `Client::walk` is not echoed.
    SelfMoved { position: [f32; 3], heading: f32 },
    /// A player or NPC came into view, or is shown again with a new look.
    Added(Box<Actor>),
    Moved { guid: u64, position: [f32; 3], heading: f32 },
    Removed { guid: u64 },
    /// `name` is empty for an actor that speaks by guid only.
    Chat { speaker: u64, name: String, text: String },
    /// A line without a speaker.
    System(String),
    /// Any other message, tunnel removed: a little-endian u16 family, mostly a u16 kind, the body.
    Packet(Vec<u8>),
    /// The connection is over. Nothing follows.
    Disconnected(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub name: String,
    pub sky: String,
    pub id: u32,
    /// The zone whose terrain is shown; differs from `id` for an instance.
    pub geometry: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    Player,
    Npc,
}

/// `model` is an id of `Models.txt`; the texts name assets, with `<race>`, `<gender>` and
/// `<hairtype>` left for the renderer to fill in.
#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    pub guid: u64,
    pub kind: ActorKind,
    /// Empty when the name is only an id and no locale is loaded (`load_names`).
    pub name: String,
    pub name_id: i32,
    pub model: i32,
    pub scale: f32,
    pub position: [f32; 3],
    /// Radians, 0 facing +z; the client's `atan2(x, z)`.
    pub heading: f32,
    pub texture: String,
    pub tint: String,
    pub tint_id: i32,
    pub attachments: Vec<NpcAttachment>,
    pub head: String,
    pub hair: String,
    pub hair_color: i32,
    pub eye_color: i32,
    pub skin_tone: String,
    pub face_paint: String,
    pub customization: String,
    /// `Client::interact` does something.
    pub interactable: bool,
}

/// (R) The most attachments of one player that are read.
const MAX_ATTACHMENTS: u32 = 64;

/// One message as events; a message that is not understood becomes one `Event::Packet`.
pub(crate) fn decode(message: Vec<u8>, out: &mut Vec<Event>) {
    let known = out.len();
    if read(&message, out).is_none() {
        out.truncate(known);
        out.push(Event::Packet(message));
    }
}

fn read(message: &[u8], out: &mut Vec<Event>) -> Option<()> {
    let mut r = Reader(message);
    match r.u16()? {
        // The player's own record: a length, ids, two texts, counters, looks, then the place.
        12 => {
            r.skip(4 + 8 + 8 + 4)?;
            r.text()?;
            r.text()?;
            r.skip(8)?;
            for _ in 0..3 {
                r.text()?;
            }
            r.skip(20)?;
            let (position, heading) = r.place()?;
            out.push(Event::SelfMoved { position, heading });
            // The rest (inventory, quests, coins) is for the interface.
            out.push(Event::Packet(message.to_vec()));
        }
        31 => {
            let name = r.text()?;
            r.skip(4)?;
            let (position, heading) = r.place()?;
            let sky = r.text()?;
            r.skip(2)?;
            let id = r.u32()?;
            r.skip(4)?;
            let geometry = r.u32()?;
            out.push(Event::Zone(Zone { name, sky, id, geometry }));
            out.push(Event::SelfMoved { position, heading });
        }
        43 => {
            let name = r.text()?;
            r.skip(4 + 2)?;
            let sky = r.text()?;
            r.skip(1)?;
            let (id, geometry) = (r.u32()?, r.u32()?);
            out.push(Event::Zone(Zone { name, sky, id, geometry }));
        }
        35 => match r.u16()? {
            1 => out.push(Event::Added(Box::new(player(&mut r)?))),
            2 => out.push(Event::Added(Box::new(npc(message)?))),
            3 => {
                r.skip(2)?;
                out.push(Event::Removed { guid: r.u64()? });
            }
            _ => return None,
        },
        38 => {
            if r.u16()? != 12 {
                return None;
            }
            let (position, heading) = r.place()?;
            out.push(Event::SelfMoved { position, heading });
        }
        125 => {
            let guid = r.u64()?;
            let (position, facing) = (r.floats::<3>()?, r.floats::<3>()?);
            out.push(Event::Moved { guid, position, heading: facing[0].atan2(facing[2]) });
        }
        15 => match r.u16()? {
            1 => {
                let line = social_chat::decode_packet_chat(message).ok()?;
                let (first, last) = (line.sender_name.first, line.sender_name.last);
                out.push(Event::Chat {
                    speaker: line.sender_guid,
                    name: format!("{first} {last}").trim().to_owned(),
                    text: line.message,
                });
            }
            3 => out.push(Event::System(chat::system_text(message)?)),
            4 => {
                let speaker = r.u64()?;
                let text = locale_text(r.i32()?)?;
                out.push(Event::Chat { speaker, name: String::new(), text });
            }
            _ => return None,
        },
        77 => out.push(Event::System(chat::broadcast_text(message)?)),
        _ => return None,
    }
    Some(())
}

/// 35/1, in the order `players.rs` `build_add_pc` writes it.
fn player(r: &mut Reader) -> Option<Actor> {
    let guid = r.u64()?;
    r.skip(12)?;
    let (first, last) = (r.text()?, r.text()?);
    let model = r.i32()?;
    r.skip(12)?;
    let (position, heading) = r.place()?;
    let count = r.u32()?;
    if count > MAX_ATTACHMENTS {
        return None;
    }
    let mut attachments = Vec::new();
    for _ in 0..count {
        attachments.push(NpcAttachment {
            model_name: r.text()?,
            texture_alias: r.text()?,
            tint_alias: r.text()?,
            tint_id: r.i32()?,
            composite_effect_id: r.i32()?,
            slot: r.i32()?,
        });
    }
    let (head, hair) = (r.text()?, r.text()?);
    let (hair_color, eye_color) = (r.i32()?, r.i32()?);
    r.skip(4)?;
    Some(Actor {
        guid,
        kind: ActorKind::Player,
        name: format!("{first} {last}").trim().to_owned(),
        name_id: 0,
        model,
        scale: 1.0,
        position,
        heading,
        texture: String::new(),
        tint: String::new(),
        tint_id: 0,
        attachments,
        head,
        hair,
        hair_color,
        eye_color,
        skin_tone: r.text()?,
        face_paint: r.text()?,
        customization: r.text()?,
        interactable: true,
    })
}

fn npc(message: &[u8]) -> Option<Actor> {
    let spawn = parse_add_npc(message).ok()?;
    let [x, y, z, _] = spawn.position;
    let [fx, _, fz, _] = spawn.rotation;
    if [x, y, z, fx, fz, spawn.scale].iter().any(|value| !value.is_finite()) {
        return None;
    }
    Some(Actor {
        guid: spawn.actor_id,
        kind: ActorKind::Npc,
        name: match spawn.npc_name {
            name if !name.is_empty() => name,
            _ => locale_text(spawn.name_string_id).unwrap_or_default(),
        },
        name_id: spawn.name_string_id,
        model: spawn.model_id,
        scale: spawn.scale,
        position: [x, y, z],
        heading: fx.atan2(fz),
        texture: spawn.texture_alias,
        tint: spawn.tint_alias,
        tint_id: spawn.tint_id,
        attachments: spawn.attachments,
        head: spawn.head,
        hair: spawn.hair,
        hair_color: 0,
        eye_color: 0,
        skin_tone: String::new(),
        face_paint: String::new(),
        customization: spawn.model_customization,
        interactable: spawn.is_interactable != 0,
    })
}

pub(crate) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.take(count).map(|_| ())
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|value| value as i32)
    }

    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub fn text(&mut self) -> Option<String> {
        let length = self.u32()? as usize;
        Some(String::from_utf8_lossy(self.take(length)?).into_owned())
    }

    /// Finite numbers only: a renderer must not be handed a NaN.
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for value in &mut out {
            *value = f32::from_bits(self.u32()?);
        }
        out.iter().all(|value| value.is_finite()).then_some(out)
    }

    /// A position and a facing, four numbers each.
    fn place(&mut self) -> Option<([f32; 3], f32)> {
        let ([x, y, z, _], [fx, _, fz, _]) = (self.floats::<4>()?, self.floats::<4>()?);
        Some(([x, y, z], fx.atan2(fz)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(message: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        decode(message.to_vec(), &mut out);
        out
    }

    #[test]
    fn short_or_hostile_messages_stay_raw_and_never_panic() {
        let mut moved = 125u16.to_le_bytes().to_vec();
        moved.extend(9u64.to_le_bytes());
        for value in [1.0f32, 2.0, 3.0, 1.0, 0.0, 0.0] {
            moved.extend(value.to_le_bytes());
        }
        let heading = std::f32::consts::FRAC_PI_2;
        assert_eq!(events(&moved), [Event::Moved { guid: 9, position: [1.0, 2.0, 3.0], heading }]);
        for end in 0..moved.len() {
            assert_eq!(events(&moved[..end]), [Event::Packet(moved[..end].to_vec())]);
        }
        moved[10..14].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(matches!(events(&moved)[..], [Event::Packet(_)]));
        for family in 0..200u8 {
            for kind in 0..20u8 {
                for fill in [0, 1, 0x7f, 0xff] {
                    for length in [0, 3, 40, 300] {
                        let mut message = vec![family, 0, kind, 0];
                        message.resize(4 + length, fill);
                        assert!(!events(&message).is_empty());
                    }
                }
            }
        }
    }
}
