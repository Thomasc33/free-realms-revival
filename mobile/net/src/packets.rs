//! What the server's messages say, for a client that draws them. Layouts are the server's own
//! writers and readers in `osfr_tools`, which cite the original client. Nothing here trusts the
//! bytes: a message that does not parse is handed on raw.
use osfr_tools::{
    chat,
    npc_interaction::{decode_dialogue_26_3, decode_quest_offer_49_1},
    social_chat,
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
    /// The player's own body, complete. Sent on arrival and again whenever the look, the job or the
    /// clothes change. It outlives a `Zone`, and its place is where the record had it: move it by
    /// `SelfMoved` and by what you `walk`.
    Own(Box<Actor>),
    /// Play an animation, an id of `AnimationTypes.xml`. `base`: loop it whenever the actor does
    /// nothing else, until the next one; otherwise once. The guid may be the player's own.
    Animated { guid: u64, animation: i32, base: bool },
    /// A player or NPC came into view, or is shown again with a new look.
    Added(Box<Actor>),
    Moved { guid: u64, position: [f32; 3], heading: f32 },
    Removed { guid: u64 },
    /// `name` is empty for an actor that speaks by guid only.
    Chat { speaker: u64, name: String, text: String },
    /// A line without a speaker.
    System(String),
    /// What can be done with a clicked actor (26/9). Send `[26, 0, 10, 0]`, `guid` and a choice's
    /// `id` to pick one.
    Menu(Menu),
    /// An NPC speaks and waits for an answer (26/3): `[26, 0, 6, 0]` and a choice's `id`.
    Dialogue(Dialogue),
    /// A quest is offered (49/1) and stays open until answered: `[49, 0, 2, 0, 0, 0]`, `quest` and
    /// a byte, 1 for yes.
    QuestOffer(QuestOffer),
    /// Any other message, tunnel removed: a little-endian u16 family, mostly a u16 kind, the body.
    Packet(Vec<u8>),
    /// The server ended the session because it heard nothing from this client for a minute: the app
    /// was suspended, or the network was away. Nothing follows; a new `Client` enters again.
    Expired,
    /// The connection is over for any other reason. Nothing follows.
    Disconnected(String),
}

impl Event {
    /// About how much memory it holds beyond its own size.
    pub(crate) fn bytes(&self) -> usize {
        match self {
            Self::Packet(message) => message.len(),
            Self::Chat { name, text, .. } => name.len() + text.len(),
            Self::System(text) => text.len(),
            Self::Menu(Menu { choices, .. }) | Self::Dialogue(Dialogue { choices, .. }) => {
                size_of::<Choice>() * choices.len()
            }
            Self::Zone(zone) => zone.name.len() + zone.sky.len(),
            Self::Own(actor) | Self::Added(actor) => {
                let worn = |piece: &NpcAttachment| {
                    size_of::<NpcAttachment>()
                        + piece.model_name.len()
                        + piece.texture_alias.len()
                        + piece.tint_alias.len()
                };
                let words = [
                    &actor.name,
                    &actor.texture,
                    &actor.tint,
                    &actor.head,
                    &actor.hair,
                    &actor.skin_tone,
                    &actor.face_paint,
                    &actor.customization,
                ];
                size_of::<Actor>()
                    + words.iter().map(|word| word.len()).sum::<usize>()
                    + actor.attachments.iter().map(worn).sum::<usize>()
            }
            _ => 0,
        }
    }
}

/// The numbers named `text`, `name` and so on are ids for [`text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What to answer with.
    pub id: i32,
    pub text: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub guid: u64,
    pub choices: Vec<Choice>,
}

/// `GOODBYE_CHOICE` among the ids ends the talk; `QUEST_CHOICE` leads to a `QuestOffer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialogue {
    pub text: i32,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuestOffer {
    pub quest: u32,
    pub name: i32,
    pub intro: i32,
    pub description: i32,
}

/// The words of a text id in the player's locale, without the markup for the original interface.
/// `None` when there are none or no locale is loaded (`load_names`).
pub fn text(id: i32) -> Option<String> {
    locale_text(id).map(|text| plain(&text)).filter(|text| !text.is_empty())
}

fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tag)) = rest.split_once('<') {
        out += before;
        let Some((name, after)) = tag.split_once('>') else { break };
        if name.to_lowercase().trim_end_matches(['/', ' ']) == "br" {
            out.push('\n');
        }
        rest = after;
    }
    if !rest.contains('<') {
        out += rest;
    }
    out.replace("\\n", "\n").trim().into()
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
    /// The job whose clothes `attachments` are; only known for the player's own body.
    pub profile: i32,
}

impl Actor {
    /// A player with nothing filled in yet.
    fn person() -> Self {
        Self {
            guid: 0,
            kind: ActorKind::Player,
            name: String::new(),
            name_id: 0,
            model: 0,
            scale: 1.0,
            position: [0.0; 3],
            heading: 0.0,
            texture: String::new(),
            tint: String::new(),
            tint_id: 0,
            attachments: Vec::new(),
            head: String::new(),
            hair: String::new(),
            hair_color: 0,
            eye_color: 0,
            skin_tone: String::new(),
            face_paint: String::new(),
            customization: String::new(),
            interactable: false,
            profile: 0,
        }
    }
}

/// (R) The most attachments of one player that are read or kept.
const MAX_ATTACHMENTS: u32 = 64;
/// The most rows the server puts in a menu.
const MAX_CHOICES: u32 = 128;

/// One message as events; a message that is not understood becomes one `Event::Packet`. `own` is
/// the player's own body so far: its parts arrive in different messages.
pub(crate) fn decode(message: Vec<u8>, own: &mut Option<Actor>, out: &mut Vec<Event>) {
    let known = out.len();
    if read(&message, out).is_none() {
        out.truncate(known);
        dress(&message, own, out);
        out.push(Event::Packet(message));
    }
}

/// The messages that make up the player's own body. The interface needs the rest of each, so they
/// are handed on raw as well.
fn dress(message: &[u8], own: &mut Option<Actor>, out: &mut Vec<Event>) -> Option<()> {
    let mut r = Reader(message);
    match (r.u16()?, own.as_mut()) {
        // The player's own record (`startup_selfdata`): its length, then ids, look, place, name.
        (12, _) => {
            r.skip(4 + 8)?;
            let mut body = Actor { guid: r.u64()?, model: r.i32()?, ..Actor::person() };
            (body.head, body.hair) = (r.word()?, r.word()?);
            (body.hair_color, body.eye_color) = (r.i32()?, r.i32()?);
            (body.skin_tone, body.face_paint) = (r.word()?, r.word()?);
            body.customization = r.word()?;
            r.skip(20)?;
            (body.position, body.heading) = r.place()?;
            r.skip(12)?;
            body.name = format!("{} {}", r.word()?, r.word()?).trim().to_owned();
            if let Some(before) = own.take().filter(|before| before.guid == body.guid) {
                body.attachments = before.attachments;
            }
            out.push(Event::SelfMoved { position: body.position, heading: body.heading });
            *own = Some(body);
        }
        (38, Some(body)) => match r.u16()? {
            // Something put on in one job (`Inventory`), and the job.
            5 => {
                r.skip(4)?;
                let piece = attachment(&mut r)?;
                if r.i32()? != body.profile {
                    return None;
                }
                match body.attachments.iter().position(|worn| worn.slot == piece.slot) {
                    Some(at) => body.attachments[at] = piece,
                    None if body.attachments.len() < MAX_ATTACHMENTS as usize => {
                        body.attachments.push(piece);
                    }
                    None => return None,
                }
            }
            // And taken off.
            6 => {
                let slot = r.i32()?;
                if r.i32()? != body.profile {
                    return None;
                }
                body.attachments.retain(|worn| worn.slot != slot);
            }
            // The active job: its record, which begins with its id, and all it wears.
            21 => {
                let length = r.u32()? as usize;
                let profile = Reader(r.take(length)?).i32()?;
                body.attachments = attachments(&mut r)?;
                body.profile = profile;
            }
            _ => return None,
        },
        _ => return None,
    }
    // One of a batch is enough, and keeps many small messages from becoming many whole bodies.
    out.retain(|event| !matches!(event, Event::Own(_)));
    out.push(Event::Own(Box::new(own.clone()?)));
    Some(())
}

fn read(message: &[u8], out: &mut Vec<Event>) -> Option<()> {
    let mut r = Reader(message);
    match r.u16()? {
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
            8 => {
                let (guid, animation) = (r.u64()?, r.i32()?);
                r.skip(4)?;
                out.push(Event::Animated { guid, animation, base: r.take(1)? != [0] });
            }
            26 => out.push(Event::Animated { guid: r.u64()?, animation: r.i32()?, base: true }),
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
        26 => match r.u16()? {
            3 => {
                let said = decode_dialogue_26_3(message).ok()?;
                let choice = |row: &[u32; 5]| Choice { id: row[0] as i32, text: row[2] as i32 };
                out.push(Event::Dialogue(Dialogue {
                    text: said.initial_dwords[0] as i32,
                    choices: said.choices.iter().map(choice).collect(),
                }));
            }
            9 => {
                let guid = r.u64()?;
                r.skip(1)?;
                let count = r.u32().filter(|count| *count <= MAX_CHOICES)?;
                let choices = (0..count).map(|_| {
                    let id = r.i32()?;
                    r.skip(4)?;
                    let text = r.i32()?;
                    r.skip(16)?;
                    Some(Choice { id, text })
                });
                let choices = choices.collect::<Option<_>>()?;
                out.push(Event::Menu(Menu { guid, choices }));
            }
            _ => return None,
        },
        49 => {
            let offer = decode_quest_offer_49_1(message).ok()?;
            out.push(Event::QuestOffer(QuestOffer {
                quest: offer.quest_id,
                name: offer.name_string_id as i32,
                intro: offer.intro_text_string_id as i32,
                description: offer.description_string_id as i32,
            }));
        }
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
    let attachments = attachments(r)?;
    let (head, hair) = (r.text()?, r.text()?);
    let (hair_color, eye_color) = (r.i32()?, r.i32()?);
    r.skip(4)?;
    Some(Actor {
        guid,
        name: format!("{first} {last}").trim().to_owned(),
        model,
        position,
        heading,
        attachments,
        head,
        hair,
        hair_color,
        eye_color,
        skin_tone: r.text()?,
        face_paint: r.text()?,
        customization: r.text()?,
        interactable: true,
        ..Actor::person()
    })
}

fn attachments(r: &mut Reader) -> Option<Vec<NpcAttachment>> {
    let count = r.u32()?;
    if count > MAX_ATTACHMENTS {
        return None;
    }
    (0..count).map(|_| attachment(r)).collect()
}

fn attachment(r: &mut Reader) -> Option<NpcAttachment> {
    Some(NpcAttachment {
        model_name: r.word()?,
        texture_alias: r.word()?,
        tint_alias: r.word()?,
        tint_id: r.i32()?,
        composite_effect_id: r.i32()?,
        slot: r.i32()?,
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
        profile: 0,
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

    /// The name of a person or an asset. (R) The packs' longest is far shorter.
    fn word(&mut self) -> Option<String> {
        self.text().filter(|text| text.len() <= 256)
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
        decode(message.to_vec(), &mut Some(Actor::person()), &mut out);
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

    /// With the server's own writers where it has public ones; the menu as `interaction_list_packet`.
    #[test]
    fn a_talk_is_read_whole_or_not_at_all() {
        use osfr_tools::npc_interaction::*;
        let words = |words: &[i32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let rows = words(&[2, 4, 11, 3300, 0, 0, 0, 0, -5, 12, 30139, 0, 0, 0, 0]);
        let menu = [&[26, 0, 9, 0], &9u64.to_le_bytes()[..], &[0], &rows].concat();
        let choices = |ids: [(i32, i32); 2]| ids.map(|(id, text)| Choice { id, text }).to_vec();
        let mut said = decode_dialogue_26_3(&[&[26, 0, 3, 0][..], &[0; 89]].concat()).unwrap();
        said.initial_dwords[0] = 24940;
        said.choices = vec![dialogue_choice_row(310, 77), dialogue_choice_row(GOODBYE_CHOICE_RESPONSE, 8075)];
        let mut offer = [&[49, 0, 1, 0, 0, 0], &words(&[501, 1, 2, 3, 4, 5])[..], &[0; 84]].concat();
        for (message, event) in [
            (menu.clone(), Event::Menu(Menu { guid: 9, choices: choices([(4, 3300), (-5, 30139)]) })),
            (
                encode_dialogue_26_3(&said).unwrap(),
                Event::Dialogue(Dialogue { text: 24940, choices: choices([(310, 77), (300, 8075)]) }),
            ),
            (
                offer.clone(),
                Event::QuestOffer(QuestOffer { quest: 501, name: 3, intro: 1, description: 4 }),
            ),
        ] {
            assert_eq!(events(&message), [event]);
            for end in 0..message.len() {
                assert_eq!(events(&message[..end]), [Event::Packet(message[..end].to_vec())]);
            }
        }
        // A count the message does not hold, and another kind of the quest family.
        for count in [3, 129, -1] {
            let lie = [&menu[..13], &words(&[count]), &menu[17..]].concat();
            assert!(matches!(events(&lie)[..], [Event::Packet(_)]));
        }
        offer[2] = 3;
        assert!(matches!(events(&offer)[..], [Event::Packet(_)]));
        assert_eq!(plain("Hi <font color='#fff'>you</font>!<br/>Bye <broken"), "Hi you!\nBye");
    }

    /// The equipment messages, with the server's own writer of an attachment.
    #[test]
    fn clothes_follow_the_active_job() {
        let piece = |model: &str, slot: i32| {
            let id = 9i32.to_le_bytes();
            let packet = osfr_tools::inventory::equip_change_packet(
                1,
                9,
                Some(&NpcAttachment { model_name: model.into(), slot, ..Default::default() }),
                slot,
                6,
            );
            // 35/6: header, guid, item id, the attachment, then the job and two more numbers.
            [id.as_slice(), &packet[16..packet.len() - 12]].concat()
        };
        let mut own = Some(Actor::person());
        let mut send = |kind: u8, body: &[u8]| {
            let mut out = Vec::new();
            decode([&[38, 0, kind, 0], body].concat(), &mut own, &mut out);
            assert!(matches!(out.last(), Some(Event::Packet(_))));
            match out.swap_remove(0) {
                Event::Own(body) => Some(
                    body.attachments.iter().map(|worn| worn.model_name.clone()).collect::<Vec<_>>(),
                ),
                _ => None,
            }
        };
        let job = |id: i32| id.to_le_bytes();
        let hat = &piece("hat", 1)[4..];
        let active = [&4u32.to_le_bytes(), job(6).as_slice(), &1u32.to_le_bytes(), hat].concat();
        assert_eq!(send(21, &active).unwrap(), ["hat"]);
        let on = |model, slot, id| [piece(model, slot).as_slice(), &job(id), &[0; 5]].concat();
        assert_eq!(send(5, &on("boots", 5, 6)).unwrap(), ["hat", "boots"]);
        assert_eq!(send(5, &on("crown", 1, 6)).unwrap(), ["crown", "boots"]);
        assert_eq!(send(5, &on("helmet", 1, 7)), None, "another job's clothes");
        assert_eq!(send(6, &[job(5), job(6)].concat()).unwrap(), ["crown"]);
        // A hostile realm cannot pile clothes up.
        let piled = (0..500).filter_map(|slot| send(5, &on("rag", slot, 6))).last().unwrap();
        assert_eq!(piled.len(), MAX_ATTACHMENTS as usize);
        assert_eq!(send(5, &on(&"x".repeat(300), 1, 6)), None);
    }
}
