//! `.gr2` animation clips. The client reads this container (Granny 3D) with a type description that
//! each file carries, and takes over the fields it finds by name. Ours has one plain section and
//! only the fields a clip needs. The container was learned from the game's files and from nwn2mdk's
//! description of it.
use crate::{
    Result,
    bytes::{Reader, f32s, u32s},
    fail, limits,
    skeleton::{Joint, Place, back, world},
    word,
};
use std::collections::BTreeMap;

/// Values over time, straight lines between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys<const N: usize>(pub Vec<(f32, [f32; N])>);

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// From the parent.
    pub place: Keys<3>,
    /// Unit quaternions, `x y z w`.
    pub turn: Keys<4>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub place: [f32; 3],
    pub turn: [f32; 4],
    pub track: Track,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub seconds: f32,
    pub bones: Vec<Bone>,
}

const MAGIC: [u32; 4] = [0xc06c_de29, 0x2b53_a4ba, 0xa5b7_f525, 0xeee2_66f6];
/// A mark for our own set of types, so that the client goes by the description in the file.
const TAG: u32 = 0x4652_0001;
const HEAD: usize = 32 + 72 + 44;

/// A structure's fields: kind, name, the structure it holds or points to, how many.
type Field = (u32, &'static str, &'static str, u32);
const INLINE: u32 = 1;
const POINTER: u32 = 2;
const LIST: u32 = 3;
const POINTERS: u32 = 4;
const VARIANT: u32 = 5;
const TEXT: u32 = 8;
const PLACE: u32 = 9;
const REAL: u32 = 10;
const BYTE: u32 = 12;
const SHORT: u32 = 15;
const INT: u32 = 19;
const TYPES: &[(&str, &[Field])] = &[
    ("Real32", &[(REAL, "Real32", "", 0)]),
    ("Header", &[(BYTE, "Format", "", 0), (BYTE, "Degree", "", 0)]),
    ("Same", &[(INLINE, "CurveDataHeader_DaIdentity", "Header", 0), (SHORT, "Dimension", "", 0)]),
    ("Still3", &[(INLINE, "CurveDataHeader_D3Constant32f", "Header", 0), (SHORT, "Padding", "", 0), (REAL, "Controls", "", 3)]),
    ("Still4", &[(INLINE, "CurveDataHeader_D4Constant32f", "Header", 0), (SHORT, "Padding", "", 0), (REAL, "Controls", "", 4)]),
    (
        "Moving",
        &[
            (INLINE, "CurveDataHeader_DaK32fC32f", "Header", 0),
            (SHORT, "Padding", "", 0),
            (LIST, "Knots", "Real32", 0),
            (LIST, "Controls", "Real32", 0),
        ],
    ),
    ("Curve", &[(VARIANT, "CurveData", "", 0)]),
    (
        "Bone",
        &[
            (TEXT, "Name", "", 0),
            (INT, "ParentIndex", "", 0),
            (PLACE, "Transform", "", 0),
            (REAL, "InverseWorldTransform", "", 16),
            (REAL, "LODError", "", 0),
        ],
    ),
    ("Skeleton", &[(TEXT, "Name", "", 0), (LIST, "Bones", "Bone", 0), (INT, "LODType", "", 0)]),
    ("Model", &[(TEXT, "Name", "", 0), (POINTER, "Skeleton", "Skeleton", 0), (PLACE, "InitialPlacement", "", 0)]),
    (
        "Track",
        &[
            (TEXT, "Name", "", 0),
            (INT, "Flags", "", 0),
            (INLINE, "OrientationCurve", "Curve", 0),
            (INLINE, "PositionCurve", "Curve", 0),
            (INLINE, "ScaleShearCurve", "Curve", 0),
        ],
    ),
    (
        "TrackGroup",
        &[
            (TEXT, "Name", "", 0),
            (LIST, "TransformTracks", "Track", 0),
            (PLACE, "InitialPlacement", "", 0),
            (INT, "AccumulationFlags", "", 0),
            (REAL, "LoopTranslation", "", 3),
        ],
    ),
    (
        "Animation",
        &[
            (TEXT, "Name", "", 0),
            (REAL, "Duration", "", 0),
            (REAL, "TimeStep", "", 0),
            (REAL, "Oversampling", "", 0),
            (POINTERS, "TrackGroups", "TrackGroup", 0),
            (INT, "DefaultLoopCount", "", 0),
            (INT, "Flags", "", 0),
        ],
    ),
    (
        "File",
        &[
            (POINTERS, "Skeletons", "Skeleton", 0),
            (POINTERS, "Models", "Model", 0),
            (POINTERS, "TrackGroups", "TrackGroup", 0),
            (POINTERS, "Animations", "Animation", 0),
        ],
    ),
];
const BONE: usize = 4 + 4 + 68 + 64 + 4;
const TRACK: usize = 8 + 3 * 8;

/// A section under construction. A pointer is a place whose target is in the list.
#[derive(Default)]
struct Out {
    data: Vec<u8>,
    pointers: BTreeMap<u32, u32>,
    texts: BTreeMap<String, u32>,
    types: BTreeMap<&'static str, u32>,
}

impl Out {
    fn here(&self) -> u32 {
        self.data.len() as u32
    }

    fn ints(&mut self, values: &[u32]) {
        u32s(&mut self.data, values.iter().copied());
    }

    fn floats(&mut self, values: &[f32]) {
        f32s(&mut self.data, values);
    }

    fn pointer(&mut self, to: u32) {
        self.pointers.insert(self.here(), to);
        self.ints(&[0]);
    }

    fn text(&mut self, text: &str) {
        if let Some(&at) = self.texts.get(text) {
            return self.pointer(at);
        }
        unreachable!("every text is written before it is used: {text}")
    }

    fn intern(&mut self, text: &str) {
        if !self.texts.contains_key(text) {
            self.texts.insert(text.into(), self.here());
            self.data.extend(text.bytes().chain([0]));
        }
    }

    fn align(&mut self) {
        self.data.resize(self.data.len().next_multiple_of(4), 0);
    }

    fn types(&mut self) {
        TYPES.iter().flat_map(|(_, fields)| *fields).for_each(|f| self.intern(f.1));
        self.align();
        for (name, fields) in TYPES {
            self.types.insert(name, self.here());
            for &(kind, field, of, count) in *fields {
                self.ints(&[kind]);
                self.text(field);
                match self.types.get(of) {
                    Some(&at) => self.pointer(at),
                    None => self.ints(&[0]),
                }
                self.ints(&[count, 0, 0, 0, 0]);
            }
            self.ints(&[0; 8]);
        }
    }

    /// Flags, move, turn, no scale.
    fn place(&mut self, place: [f32; 3], turn: [f32; 4]) {
        self.ints(&[3]);
        self.floats(&place);
        self.floats(&turn);
        self.floats(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    }

    /// Writes a curve; the result goes into its track.
    fn curve<const N: usize>(&mut self, keys: &Keys<N>) -> (u32, u32) {
        if let [(_, only)] = keys.0[..] {
            let at = self.here();
            self.data.extend([if N == 3 { 4 } else { 5 }, 0, 0, 0]);
            self.floats(&only);
            return (self.types[if N == 3 { "Still3" } else { "Still4" }], at);
        }
        let knots = self.here();
        keys.0.iter().for_each(|(time, _)| self.floats(&[*time]));
        let controls = self.here();
        keys.0.iter().for_each(|(_, value)| self.floats(value));
        let at = self.here();
        self.data.extend([1, 1, 0, 0]);
        self.ints(&[keys.0.len() as u32]);
        self.pointer(knots);
        self.ints(&[(keys.0.len() * N) as u32]);
        self.pointer(controls);
        (self.types["Moving"], at)
    }

    fn list_of_one(&mut self, at: u32) -> u32 {
        let list = self.here();
        self.pointer(at);
        list
    }
}

fn turned(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// A move and a turn as a [`Place`].
pub fn place(at: [f32; 3], turn: [f32; 4]) -> Place {
    let [a, b, c] = turned(turn);
    [a, b, c, at]
}

fn valid_keys<const N: usize>(keys: &Keys<N>, seconds: f32) -> bool {
    let times = keys.0.iter().map(|k| k.0);
    let values = keys.0.iter().flat_map(|k| &k.1);
    (1..=limits::KEYS).contains(&keys.0.len())
        && keys.0[0].0 == 0.0
        && times.clone().all(|t| t.is_finite() && t <= seconds)
        && times.clone().zip(times.skip(1)).all(|(a, b)| a < b)
        && values.clone().all(|v| v.is_finite() && v.abs() <= limits::SIZE)
        && (N == 3 || keys.0.iter().all(|k| (k.1.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 0.01))
}

const ROOT: &str = "root";
const NAME: &str = "clip";

impl Clip {
    fn joints(&self) -> Vec<Joint> {
        let joint = |b: &Bone| Joint { name: b.name.clone(), parent: b.parent, local: place(b.place, b.turn) };
        self.bones.iter().map(joint).collect()
    }

    fn valid(&self) -> Result<()> {
        crate::skeleton::write(&self.joints())?;
        if !(self.seconds > 0.0 && self.seconds <= limits::SECONDS) {
            return fail("a clip has no usable length");
        }
        for bone in &self.bones {
            word(&bone.name)?;
            if !valid_keys(&bone.track.place, self.seconds) || !valid_keys(&bone.track.turn, self.seconds) {
                return fail(format!("the keys of {} do not fit", bone.name));
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        self.valid()?;
        let mut o = Out::default();
        o.types();
        [ROOT, NAME].into_iter().for_each(|t| o.intern(t));
        self.bones.iter().for_each(|b| o.intern(&b.name));
        o.align();

        let bones = o.here();
        for (bone, whole) in self.bones.iter().zip(world(&self.joints())) {
            o.text(&bone.name);
            o.ints(&[bone.parent.map_or(u32::MAX, |p| p as u32)]);
            o.place(bone.place, bone.turn);
            for (i, [x, y, z]) in back(&whole).into_iter().enumerate() {
                o.floats(&[x, y, z, if i == 3 { 1.0 } else { 0.0 }]);
            }
            // (R) How much is lost without this joint. All real ones are above 0.
            o.floats(&[16.0]);
        }
        let skeleton = o.here();
        o.text(ROOT);
        o.ints(&[self.bones.len() as u32]);
        o.pointer(bones);
        o.ints(&[1]);
        let model = o.here();
        o.text(ROOT);
        o.pointer(skeleton);
        o.place([0.0; 3], [0.0, 0.0, 0.0, 1.0]);

        let same = o.here();
        o.data.extend([2, 0, 9, 0]);
        // The client looks tracks up by name, in the order of the letters' numbers.
        let mut order: Vec<&Bone> = self.bones.iter().collect();
        order.sort_by(|a, b| a.name.cmp(&b.name));
        let curves: Vec<_> = order.iter().map(|b| (o.curve(&b.track.turn), o.curve(&b.track.place))).collect();
        let tracks = o.here();
        for (bone, (turn, place)) in order.iter().zip(curves) {
            o.text(&bone.name);
            o.ints(&[0]);
            for (kind, at) in [turn, place, (o.types["Same"], same)] {
                o.pointer(kind);
                o.pointer(at);
            }
        }
        let group = o.here();
        o.text(ROOT);
        o.ints(&[self.bones.len() as u32]);
        o.pointer(tracks);
        o.place([0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        o.ints(&[2]);
        o.floats(&[0.0; 3]);
        let groups = o.list_of_one(group);
        let animation = o.here();
        o.text(NAME);
        o.floats(&[self.seconds, 1.0 / 30.0, 1.0]);
        o.ints(&[1]);
        o.pointer(groups);
        o.ints(&[1, 1]);
        let lists = [skeleton, model, group, animation].map(|at| o.list_of_one(at));
        let root = o.here();
        for list in lists {
            o.ints(&[1]);
            o.pointer(list);
        }

        let (size, fixups) = (o.data.len() as u32, o.pointers.len() as u32);
        let mut rest = Vec::new();
        let data = HEAD as u32;
        u32s(&mut rest, [0, data, size, size, 4, size, size, data + size, fixups, data + size + fixups * 12, 0]);
        rest.extend(&o.data);
        o.pointers.iter().for_each(|(&at, &to)| u32s(&mut rest, [at, 0, to]));
        let mut out = Vec::new();
        u32s(&mut out, MAGIC);
        u32s(&mut out, [HEAD as u32, 0, 0, 0]);
        u32s(&mut out, [7, (HEAD - 44 + rest.len()) as u32, crc32(&rest), 72, 1, 0, o.types["File"], 0, root, TAG]);
        u32s(&mut out, [0; 8]);
        out.extend(rest);
        Ok(out)
    }

    /// Reads only what [`Clip::write`] makes.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let mut head = Reader(bytes);
        for want in MAGIC {
            if head.u32()? != want {
                return fail("not a clip this tool knows");
            }
        }
        head.take(16 + 32)?;
        let root = head.u32()?;
        head.take(HEAD - 32 - 36 - 36)?;
        let file = File::new(bytes, head.u32()? as usize)?;
        file.at(root)?;
        let list = |field: u32| file.follow(file.follow(root + field)?);
        let (skeleton, animation) = (list(4)?, list(28)?);
        let [seconds] = file.at(animation + 4)?.floats()?;
        let count = file.at(skeleton + 4)?.count(limits::JOINTS, "joints")?;
        let bones = file.follow(skeleton + 8)?;
        let tracks = file.follow(file.follow(file.follow(animation + 20)?)? + 8)?;
        let mut found = BTreeMap::new();
        for i in 0..count as u32 {
            let at = tracks + i * TRACK as u32;
            found.insert(file.text(at)?, Track { turn: file.curve(at + 8)?, place: file.curve(at + 16)? });
        }
        let mut clip = Self { seconds, bones: Vec::new() };
        for i in 0..count as u32 {
            let at = bones + i * BONE as u32;
            let name = file.text(at)?;
            let mut r = file.at(at + 4)?;
            let parent = r.u32()?;
            r.u32()?;
            let Some(track) = found.remove(&name) else { return fail("a joint without a track") };
            let parent = (parent != u32::MAX).then_some(parent as usize);
            clip.bones.push(Bone { name, parent, place: r.floats()?, turn: r.floats()?, track });
        }
        Ok(clip)
    }
}

struct File<'a> {
    data: &'a [u8],
    pointers: BTreeMap<u32, u32>,
}

impl<'a> File<'a> {
    fn new(bytes: &'a [u8], size: usize) -> Result<Self> {
        let mut r = Reader(bytes);
        r.take(HEAD)?;
        let data = r.take(size)?;
        let mut pointers = BTreeMap::new();
        while !r.0.is_empty() {
            let (at, _, to) = (r.u32()?, r.u32()?, r.u32()?);
            pointers.insert(at, to);
        }
        Ok(Self { data, pointers })
    }

    fn follow(&self, at: u32) -> Result<u32> {
        // Room for every offset added to it later.
        match self.pointers.get(&at) {
            Some(&to) if (to as usize) < self.data.len() => Ok(to),
            _ => fail("a clip points nowhere"),
        }
    }

    fn at(&self, at: u32) -> Result<Reader<'a>> {
        self.data.get(at as usize..).map(Reader).map_or_else(|| fail("the file ends too early"), Ok)
    }

    fn text(&self, at: u32) -> Result<String> {
        let text = self.at(self.follow(at)?)?.0;
        let end = text.iter().take(limits::NAME + 1).position(|&b| b == 0);
        end.map_or_else(|| fail("a name is too long"), |end| Ok(String::from_utf8_lossy(&text[..end]).into_owned()))
    }

    fn curve<const N: usize>(&self, at: u32) -> Result<Keys<N>> {
        let data = self.follow(at + 4)?;
        let mut r = self.at(data)?;
        let moving = r.u32()? & 0xff == 1;
        if !moving {
            return Ok(Keys(vec![(0.0, r.floats()?)]));
        }
        let count = r.count(limits::KEYS, "keys")?;
        let (mut knots, mut controls) = (self.at(self.follow(data + 8)?)?, self.at(self.follow(data + 16)?)?);
        let mut keys = Vec::new();
        for _ in 0..count {
            let time = knots.take(4)?.try_into().map(f32::from_le_bytes).unwrap_or_default();
            keys.push((time, controls.floats()?));
        }
        Ok(Keys(keys))
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 })
    })
}
