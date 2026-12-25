//! `.adr` actors: which mesh, skeleton, clips, colours and seat belong together. The file is made of
//! records, `kind, length, value`, and most values are records again.
use crate::{
    Error, Result, fail, file_name, limits,
    mesh::{TINT, Use, param},
    name_hash, word,
};

/// Another texture the same model can wear. The default one is worn when nobody asks.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub name: String,
    pub material: u8,
    pub of: Use,
    pub file: String,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tint {
    pub name: String,
    pub material: u8,
    pub color: [f32; 3],
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    /// A slot of the client's `AnimationTypes.xml`, such as `tractor_loc_run`.
    pub slot: String,
    pub file: String,
    pub seconds: f32,
}

/// A sound that comes from the model. The client takes one of its files each time.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub name: String,
    pub files: Vec<String>,
    /// It goes round and round: always, or as long as a clip plays that starts it.
    pub lasting: bool,
    pub always: bool,
    /// 0 to 1.
    pub volume: f32,
    /// Metres (R).
    pub reach: f32,
    /// Slots that start it, and when in the clip.
    pub starts: Vec<(String, Vec<f32>)>,
}

/// How a piece is held.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Held {
    /// It stands by itself.
    #[default]
    Alone,
    /// Its mesh hangs on the joints of whoever wears it.
    Worn,
    /// It does not bend, and one joint of the wearer carries it.
    Carried(String),
}

/// Where a rider sits.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub joint: String,
    /// The `animSlotPrefix` of a mount type in `AnimationTypes.xml`. It chooses the rider's pose.
    pub ride: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Actor {
    pub skeleton: Option<String>,
    pub mesh: String,
    pub materials: String,
    pub looks: Vec<Look>,
    pub tints: Vec<Tint>,
    pub animations: Vec<Animation>,
    pub sounds: Vec<Sound>,
    /// The body zones under it that are not drawn, by the bits of the client's `OcclusionZones.xml`.
    pub hides: u32,
    pub held: Held,
    /// What a piece on the head does with the hair: 0 none is drawn, 2 hair made for hats.
    pub hair: Option<u8>,
    /// `Head`, `Chest`, `Legs`, `Feet`, `Hands`, `Shoulders`, `Weapon`: the place it is worn in.
    pub place: Option<String>,
    pub seat: Option<Seat>,
}

type Records<'a> = Vec<(u8, &'a [u8])>;

fn records(mut bytes: &[u8]) -> Result<Records<'_>> {
    let mut out = Vec::new();
    while let [kind, length, rest @ ..] = bytes {
        let (length, rest) = match (*length, rest) {
            (0xff, [a, b, c, d, rest @ ..]) => (u32::from_be_bytes([*a, *b, *c, *d]) as usize, rest),
            (0xff, _) | (0x80.., []) => return fail("the file ends too early"),
            (high @ 0x80.., [low, rest @ ..]) => (usize::from(high & 0x7f) << 8 | usize::from(*low), rest),
            (short, rest) => (short.into(), rest),
        };
        if length > rest.len() {
            return fail("the file ends too early");
        }
        out.push((*kind, &rest[..length]));
        bytes = &rest[length..];
    }
    if bytes.is_empty() { Ok(out) } else { fail("the file ends too early") }
}

fn first<'a>(records: &Records<'a>, kind: u8) -> Option<&'a [u8]> {
    records.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v)
}

fn text(records: &Records, kind: u8) -> Result<String> {
    match first(records, kind) {
        Some([name @ .., 0]) => Ok(String::from_utf8_lossy(name).into_owned()),
        _ => fail("an actor lacks a name"),
    }
}

/// Numbers leave out the zero bytes they start with.
fn number(records: &Records, kind: u8) -> u32 {
    first(records, kind).unwrap_or_default().iter().take(4).fold(0, |n, &b| n << 8 | u32::from(b))
}

fn float(records: &Records, kind: u8, most: f32) -> Result<f32> {
    let value = f32::from_bits(number(records, kind));
    if (0.0..=most).contains(&value) { Ok(value) } else { fail("a number is out of range") }
}

/// The rows of a list. A list of more than one starts with its length.
fn rows<'a>(bytes: &'a [u8]) -> Result<Vec<Records<'a>>> {
    let rows: Vec<_> = records(bytes)?.into_iter().filter(|(k, _)| *k == 1).collect();
    if rows.len() > limits::ROWS {
        return fail("an actor's list is too long");
    }
    rows.into_iter().map(|(_, v)| records(v)).collect()
}

/// The rows that stand between the fields of a row.
fn inner<'a>(row: &Records<'a>) -> Result<Vec<Records<'a>>> {
    row.iter().filter(|(k, _)| *k == 1).take(limits::ROWS).map(|(_, v)| records(v)).collect()
}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn put(mut self, kind: u8, value: &[u8]) -> Self {
        self.0.push(kind);
        match value.len() {
            short @ ..0x80 => self.0.push(short as u8),
            long @ ..0x7f00 => self.0.extend([0x80 | (long >> 8) as u8, long as u8]),
            huge => {
                self.0.push(0xff);
                self.0.extend((huge as u32).to_be_bytes());
            }
        }
        self.0.extend(value);
        self
    }

    fn text(self, kind: u8, text: &str) -> Self {
        self.put(kind, &[text.as_bytes(), &[0]].concat())
    }

    /// Left out when it is 0.
    fn number(self, kind: u8, n: u32) -> Self {
        let from = n.leading_zeros() as usize / 8;
        if n == 0 { self } else { self.put(kind, &n.to_be_bytes()[from..]) }
    }

    fn rows(self, kind: u8, rows: Vec<Out>) -> Self {
        if rows.is_empty() {
            return self;
        }
        self.put(kind, &Out::default().list(rows).0)
    }

    fn list(self, rows: Vec<Out>) -> Self {
        let out = if rows.len() > 1 { self.put(254, &[1, 1, rows.len() as u8]) } else { self };
        rows.into_iter().fold(out, |out, row| out.put(1, &row.0))
    }

    /// Written also when it is 0.
    fn float(self, kind: u8, value: f32) -> Self {
        if value == 0.0 { self.put(kind, &[0]) } else { self.number(kind, value.to_bits()) }
    }
}

impl Sound {
    /// The links of a file go by number. (R) The numbers of the game's own sounds are below 65,536.
    fn id(&self, mesh: &str) -> u32 {
        0x40_0000 | name_hash(&format!("{mesh} {}", self.name)) & 0x3f_ffff
    }

    fn valid(&self) -> Result<()> {
        word(&self.name)?;
        if self.files.is_empty() || self.files.len() > limits::SOUND_FILES || self.starts.len() > limits::ROWS {
            return fail(format!("the sound {} has no file or too many", self.name));
        }
        self.files.iter().try_for_each(|f| file_name(f, &["mp3", "ogg", "wav"]))?;
        if self.always && !self.lasting {
            return fail(format!("{} plays always, so it must be a lasting sound", self.name));
        }
        if !(0.0..=1.0).contains(&self.volume) || !(1.0..=limits::REACH).contains(&self.reach) {
            return fail(format!("the volume or reach of {} is out of range", self.name));
        }
        for (slot, seconds) in &self.starts {
            word(slot)?;
            let good = seconds.iter().all(|s| (0.0..=limits::SECONDS).contains(s));
            if !good || seconds.is_empty() || seconds.len() > limits::ROWS {
                return fail(format!("{} starts {} at no usable time", slot, self.name));
            }
        }
        Ok(())
    }
}

const USES: [Use; 3] = [Use::Diffuse, Use::TintMask, Use::Glow];

impl Actor {
    pub fn needs(&self) -> Vec<String> {
        let names = [&self.mesh, &self.materials].into_iter().chain(&self.skeleton);
        let mut names: Vec<String> = names
            .chain(self.looks.iter().map(|l| &l.file))
            .chain(self.animations.iter().map(|a| &a.file))
            .chain(self.sounds.iter().flat_map(|s| &s.files))
            .cloned()
            .collect();
        names.iter_mut().for_each(|n| n.make_ascii_lowercase());
        names.sort();
        names.dedup();
        names
    }

    fn valid(&self) -> Result<()> {
        file_name(&self.mesh, &["dme"])?;
        file_name(&self.materials, &["dma"])?;
        self.skeleton.iter().try_for_each(|s| file_name(s, &["dsk"]))?;
        if self.looks.len().max(self.tints.len()).max(self.animations.len()).max(self.sounds.len()) > limits::ROWS {
            return fail("an actor's list is too long");
        }
        let numbers = self.looks.iter().map(|l| l.material).chain(self.tints.iter().map(|t| t.material));
        if numbers.into_iter().any(|m| usize::from(m) >= limits::MATERIALS) {
            return fail("a look or colour is for a material no mesh can have");
        }
        for look in &self.looks {
            word(&look.name)?;
            file_name(&look.file, &["dds"])?;
        }
        for tint in &self.tints {
            word(&tint.name)?;
            if tint.color.iter().any(|c| !(0.0..=1.0).contains(c)) {
                return fail(format!("the colour {} is not between 0 and 1", tint.name));
            }
        }
        self.sounds.iter().try_for_each(Sound::valid)?;
        let ids: std::collections::BTreeSet<u32> = self.sounds.iter().map(|s| s.id(&self.mesh)).collect();
        if ids.len() != self.sounds.len() {
            return fail("two sounds have the same name or number: call one of them something else");
        }
        if !self.animations.is_empty() && self.skeleton.is_none() {
            return fail("clips need a skeleton");
        }
        for animation in &self.animations {
            word(&animation.slot)?;
            file_name(&animation.file, &["gr2"])?;
            if !(animation.seconds > 0.0 && animation.seconds <= limits::SECONDS) {
                return fail(format!("{} has no usable length", animation.slot));
            }
        }
        if let Held::Carried(joint) = &self.held {
            word(joint)?;
        }
        self.place.iter().try_for_each(|p| word(p))?;
        if let Some(seat) = &self.seat {
            if self.skeleton.is_none() {
                return fail("a seat needs a skeleton");
            }
            word(&seat.joint)?;
            word(&seat.ride)?;
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        self.valid()?;
        let row = Out::default;
        let mut out = row();
        if let Some(skeleton) = &self.skeleton {
            out = out.put(1, &row().text(1, skeleton).0);
        }
        out = out.put(2, &row().text(1, &self.mesh).text(2, &self.materials).0);
        let sounds = self.sounds.iter().map(|s| {
            let r = row().number(2, s.id(&self.mesh)).text(3, &s.name);
            // What the game's own files have most often: how it plays, and for a lasting one, that it has no end.
            let r = if s.lasting { r.put(14, &[2]).put(15, &[3]).put(18, &[0]) } else { r.put(14, &[8]).put(15, &[2]) };
            let r = r.float(19, s.volume).float(23, 0.3).float(27, s.reach);
            r.list(s.files.iter().map(|f| row().text(1, f)).collect())
        });
        let sounds = row().rows(1, sounds.collect());
        if !sounds.0.is_empty() {
            out = out.put(3, &sounds.0);
        }
        let link = |s: &Sound| row().put(2, &[1]).text(3, &s.name).text(4, &s.name).number(5, s.id(&self.mesh));
        let default = |row: Out, yes: bool, kind: u8| if yes { row.put(kind, &[1]) } else { row };
        let looks = self.looks.iter().map(|l| {
            let r = row().number(2, l.material.into()).number(3, param(l.of)).text(4, &l.name).text(5, &l.file);
            default(r, l.default, 7)
        });
        let tints = self.tints.iter().map(|t| {
            let r = row().number(2, t.material.into()).number(3, name_hash(TINT)).text(4, &t.name);
            let [red, green, blue] = t.color.map(|c| (c + 0.0).to_bits());
            default(r.number(5, red).number(6, green).number(7, blue), t.default, 8)
        });
        let clips =
            self.animations.iter().map(|a| row().text(1, &a.slot).text(2, &a.file).number(4, a.seconds.to_bits()));
        out = out.rows(5, looks.collect()).rows(6, tints.collect());
        let always = self.sounds.iter().filter(|s| s.always).map(link);
        out = out.rows(7, always.collect()).rows(9, clips.collect());
        let slots: std::collections::BTreeSet<&String> =
            self.sounds.iter().flat_map(|s| s.starts.iter().map(|(slot, _)| slot)).collect();
        let slots = slots.into_iter().map(|slot| {
            let starts = self
                .sounds
                .iter()
                .flat_map(|s| s.starts.iter().filter(|(of, _)| of == slot).map(move |(_, at)| (s, at)));
            let starts = starts.map(|(s, at)| {
                let r = if s.lasting { link(s).put(6, &[1]) } else { link(s) };
                r.list(at.iter().map(|&t| row().float(1, t)).collect())
            });
            row().text(2, slot).list(starts.collect())
        });
        out = out.rows(10, slots.collect());
        if self.hides != 0 {
            out = out.put(14, &row().number(2, self.hides).0);
        }
        out = out.put(
            15,
            &match &self.held {
                Held::Alone => row().put(1, &[0]),
                Held::Worn => row().put(1, &[2]).put(3, &[1]),
                Held::Carried(joint) => row().put(1, &[3]).text(2, joint),
            }
            .0,
        );
        if let Some(hair) = self.hair {
            out = out.put(16, &row().put(2, &[hair]).0);
        }
        if let Some(place) = &self.place {
            out = out.put(18, &row().text(5, place).0);
        }
        if let Some(Seat { joint, ride }) = &self.seat {
            let stand = format!("{ride}_loc_stand");
            let ends = row().text(1, joint).0;
            let seat = row().text(3, joint).text(4, &stand).put(1, &ends).put(2, &ends);
            out = out.put(20, &row().text(9, ride).put(1, &seat.0).0);
        }
        Ok(out.0)
    }

    pub fn read(bytes: &[u8]) -> Result<Self> {
        let all = records(bytes)?;
        let part = |kind: u8| first(&all, kind).map(records).transpose();
        let list = |kind: u8| first(&all, kind).map(rows).transpose().map(Option::unwrap_or_default);
        let Some(model) = part(2)? else {
            return fail("an actor without a mesh");
        };
        let mut actor = Self { mesh: text(&model, 1)?, materials: text(&model, 2)?, ..Self::default() };
        actor.skeleton = part(1)?.map(|r| text(&r, 1)).transpose()?;
        for r in list(5)? {
            let hash = number(&r, 3);
            let Some(of) = USES.into_iter().find(|&u| param(u) == hash) else {
                return fail("an actor changes a texture this tool does not know");
            };
            let (name, file) = (text(&r, 4)?, text(&r, 5)?);
            let material = number(&r, 2) as u8;
            actor.looks.push(Look { name, material, of, file, default: first(&r, 7).is_some() });
        }
        for r in list(6)? {
            let color = [float(&r, 5, 1.0)?, float(&r, 6, 1.0)?, float(&r, 7, 1.0)?];
            let material = number(&r, 2) as u8;
            actor.tints.push(Tint { name: text(&r, 4)?, material, color, default: first(&r, 8).is_some() });
        }
        for r in list(9)? {
            let seconds = float(&r, 4, limits::SECONDS)?;
            actor.animations.push(Animation { slot: text(&r, 1)?, file: text(&r, 2)?, seconds });
        }
        if let Some(r) = part(3)? {
            for r in first(&r, 1).map(rows).transpose()?.unwrap_or_default() {
                let files = inner(&r)?.iter().map(|f| text(f, 1)).collect::<Result<_>>()?;
                let (volume, reach) = (float(&r, 19, 1.0)?, float(&r, 27, limits::REACH)?);
                let (name, lasting) = (text(&r, 3)?, first(&r, 18).is_some());
                actor.sounds.push(Sound { name, files, lasting, always: false, volume, reach, starts: Vec::new() });
            }
        }
        // Each number once, and short names first: a file from a stranger may ask for them thousands of times.
        file_name(&actor.mesh, &["dme"])?;
        actor.sounds.iter().try_for_each(|s| word(&s.name))?;
        let ids: Vec<u32> = actor.sounds.iter().map(|s| s.id(&actor.mesh)).collect();
        let find = |r: &Records| {
            ids.iter()
                .position(|id| *id == number(r, 5))
                .ok_or_else(|| Error("an actor starts a sound it does not have".into()))
        };
        for r in list(7)? {
            actor.sounds[find(&r)?].always = true;
        }
        for slot in list(10)? {
            let name = text(&slot, 2)?;
            word(&name)?;
            for r in inner(&slot)? {
                let seconds = inner(&r)?.iter().map(|t| float(t, 1, limits::SECONDS)).collect::<Result<_>>()?;
                actor.sounds[find(&r)?].starts.push((name.clone(), seconds));
            }
        }
        actor.hides = part(14)?.map_or(0, |r| number(&r, 2));
        if let Some(r) = part(15)? {
            actor.held = match number(&r, 1) {
                0 => Held::Alone,
                2 => Held::Worn,
                3 => Held::Carried(text(&r, 2)?),
                _ => return fail("an actor is held in a way this tool does not know"),
            };
        }
        actor.hair = part(16)?.map(|r| number(&r, 2) as u8);
        actor.place = part(18)?.map(|r| text(&r, 5)).transpose()?;
        if let Some(r) = part(20)? {
            let seat = first(&r, 1).map(records).transpose()?.unwrap_or_default();
            actor.seat = Some(Seat { joint: text(&seat, 3)?, ride: text(&r, 9)? });
        }
        Ok(actor)
    }
}
