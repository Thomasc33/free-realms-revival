//! Granny `.gr2` animation clips: container, type tree and transform curves.
//!
//! A clip carries its own type descriptions, so this reads fields by name and works for both
//! pointer sizes and both container versions in the packs. Container and curve layouts follow
//! nwn2mdk's `gr2.h`/`gr2.cpp` (Apache-2.0).
mod oodle1;

use crate::{Error, Reader, Result};
use std::{cell::Cell, collections::HashMap};

const MAGIC_32: [u8; 4] = [0x29, 0xde, 0x6c, 0xc0];
const MAGIC_64: [u8; 4] = [0xe5, 0x9b, 0x49, 0x5e];
const BAD: Error = Error::Invalid("GR2");
/// (R) All sections together. The largest real clip unpacks to 0.8 MB.
const UNPACKED: usize = 16 << 20;
/// (R) See [`File::spend`]. The most a real clip needs is 252,330.
const BUDGET: usize = 2_000_000;

/// A place in the unpacked file: section and offset.
type At = (u32, u32);

fn after((section, at): At, bytes: u32) -> Result<At> {
    Ok((section, at.checked_add(bytes).ok_or(BAD)?))
}

/// A B-spline of any dimension. `knots` is empty for a track that stays at identity.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve {
    degree: usize,
    knots: Vec<f32>,
    controls: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub bone: String,
    pub position: Curve,
    pub rotation: Curve,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clip {
    pub duration: f32,
    pub tracks: Vec<Track>,
}

impl Curve {
    pub fn is_identity(&self) -> bool {
        self.knots.is_empty()
    }

    /// The value at `time` (de Boor), or `None` for identity.
    pub fn sample<const N: usize>(&self, time: f32) -> Option<[f32; N]> {
        let count = self.knots.len();
        let control = |i: usize| -> Option<[f32; N]> {
            self.controls.get(i * N..i * N + N)?.try_into().ok()
        };
        let k = self.degree;
        if count <= k.max(1) {
            return control(0);
        }
        // The stored knots, clamped at both ends: `u(j)` for j in 0..=count + k.
        let u = |j: usize| if j <= k { 0.0 } else { self.knots[(j - 1).min(count - 1)] };
        let mut span = k;
        while span < count - 1 && u(span + 1) <= time {
            span += 1;
        }
        let mut d = [[0.0; N]; 4];
        for j in 0..=k {
            d[j] = control(span - k + j)?;
            // Neighbouring quaternions may have opposite signs; blend the short way.
            if N == 4 && j > 0 && (0..N).map(|i| d[j][i] * d[j - 1][i]).sum::<f32>() < 0.0 {
                d[j] = d[j].map(|v| -v);
            }
        }
        for r in 1..=k {
            for j in (r..=k).rev() {
                let (from, to) = (u(span + j - k), u(span + 1 + j - r));
                let t = if to > from { ((time - from) / (to - from)).clamp(0.0, 1.0) } else { 0.0 };
                for i in 0..N {
                    d[j][i] = d[j - 1][i] * (1.0 - t) + d[j][i] * t;
                }
            }
        }
        Some(d[k])
    }
}

/// One member of a structure type.
#[derive(Clone)]
struct Member {
    kind: u32,
    name: String,
    of: Option<At>,
    offset: u32,
    count: u32,
}

struct File {
    sections: Vec<Vec<u8>>,
    pointers: HashMap<At, At>,
    pointer_size: u32,
    /// What may still be read, see [`File::spend`].
    budget: Cell<usize>,
}

pub fn parse_clip(bytes: &[u8]) -> Result<Clip> {
    let (file, root_type, root) = File::open(bytes)?;
    let mut clip = Clip::default();
    let root = file.object(root_type, root)?;
    let Some(animation) = root.array("Animations")?.into_iter().next() else {
        return Err(Error::Unsupported("GR2 without an animation"));
    };
    clip.duration = animation.f32("Duration")?;
    for group in animation.array("TrackGroups")? {
        for track in group.array("TransformTracks")? {
            clip.tracks.push(Track {
                bone: track.string("Name")?,
                position: track.curve("PositionCurve", clip.duration, 3)?,
                rotation: track.curve("OrientationCurve", clip.duration, 4)?,
            });
        }
    }
    Ok(clip)
}

impl File {
    /// Returns the file with its root type and root object.
    fn open(bytes: &[u8]) -> Result<(Self, At, At)> {
        let pointer_size = match bytes.get(..4) {
            Some(magic) if magic == MAGIC_32 => 4,
            Some(magic) if magic == MAGIC_64 => 8,
            _ => return Err(Error::BadMagic("GR2")),
        };
        let mut r = Reader::new(bytes, "GR2");
        r.take(32)?;
        let version = r.u32()?;
        if !(6..=7).contains(&version) {
            return Err(Error::Version("GR2", version));
        }
        r.take(8)?;
        let (table, count) = (r.u32()?, r.u32()?);
        let (root_type, root) = ((r.u32()?, r.u32()?), (r.u32()?, r.u32()?));
        if count > 64 {
            return Err(Error::Limit("GR2"));
        }
        let from = |at: u32| bytes.get(at as usize..).ok_or(Error::Truncated("GR2"));
        let mut r = Reader::new(from(table.saturating_add(32))?, "GR2");
        let mut file = File { sections: Vec::new(), pointers: HashMap::new(), pointer_size, budget: Cell::new(BUDGET) };
        let mut total = 0;
        for section in 0..count {
            let format = r.u32()?;
            let (at, stored) = (r.u32()?, r.u32()? as usize);
            let raw = r.u32()? as usize;
            r.u32()?; // alignment
            let stops = [r.u32()? as usize, r.u32()? as usize, raw];
            let (fixups, fixup_count) = (r.u32()?, r.u32()?);
            r.take(8)?; // byte-swap table: these files are all little-endian
            total += raw.max(stored);
            if total > UNPACKED || stops.iter().any(|&stop| stop > raw) {
                return Err(Error::Limit("GR2"));
            }
            let data = from(at)?.get(..stored).ok_or(Error::Truncated("GR2"))?;
            file.sections.push(match format {
                _ if stored == 0 => Vec::new(),
                0 => data.to_vec(),
                2 => oodle1::decompress(data, stops)?,
                _ => return Err(Error::Unsupported("GR2 compression")),
            });
            file.spend(fixup_count as usize)?;
            if fixup_count > 0 {
                let mut r = Reader::new(from(fixups)?, "GR2");
                for _ in 0..fixup_count {
                    let (at, target) = (r.u32()?, (r.u32()?, r.u32()?));
                    file.pointers.insert((section, at), target);
                }
            }
        }
        Ok((file, root_type, root))
    }

    /// Many places in a file may name the same data, so a tiny file could ask for gigabytes.
    /// Everything read through a pointer is therefore paid for from one budget.
    fn spend(&self, cost: usize) -> Result<()> {
        let left = self.budget.get().checked_sub(cost).ok_or(Error::Limit("GR2"))?;
        self.budget.set(left);
        Ok(())
    }

    fn text(&self, at: At) -> Result<String> {
        let text = self.at(at)?.string()?;
        self.spend(text.len())?;
        Ok(text)
    }

    fn at(&self, at: At) -> Result<Reader<'_>> {
        let section = self.sections.get(at.0 as usize).ok_or(BAD)?;
        Ok(Reader::new(section.get(at.1 as usize..).ok_or(BAD)?, "GR2"))
    }

    fn members(&self, mut at: At, depth: u32) -> Result<Vec<Member>> {
        let mut members = Vec::new();
        let mut offset = 0u32;
        let p = self.pointer_size;
        // (R) The largest real type has 14 members.
        for _ in 0..256 {
            self.spend(1)?;
            let kind = self.at(at)?.u32()?;
            if kind == 0 || kind > 22 {
                return Ok(members);
            }
            let name = match self.pointers.get(&after(at, 4)?) {
                Some(&name) => self.text(name)?,
                None => String::new(),
            };
            let of = self.pointers.get(&after(at, 4 + p)?).copied();
            let count = self.at(after(at, 4 + 2 * p)?)?.u32()?.max(1);
            let member = Member { kind, name, of, offset, count };
            let size = self.size(&member, depth)?.checked_mul(count).ok_or(BAD)?;
            offset = offset.checked_add(size).ok_or(BAD)?;
            members.push(member);
            at = after(at, 4 + 2 * p + 4 + 12 + p)?;
        }
        Err(BAD)
    }

    /// The size of a structure with these members.
    fn whole(&self, members: &[Member], depth: u32) -> Result<u32> {
        let Some(last) = members.last() else { return Ok(0) };
        let size = self.size(last, depth)?.checked_mul(last.count);
        size.and_then(|size| size.checked_add(last.offset)).ok_or(BAD)
    }

    fn size(&self, member: &Member, depth: u32) -> Result<u32> {
        let p = self.pointer_size;
        Ok(match member.kind {
            1 if depth > 8 => return Err(BAD),
            1 => self.whole(&self.members(member.of.ok_or(BAD)?, depth + 1)?, depth + 1)?,
            2 | 6 | 8 | 22 => p,
            3 | 4 => 4 + p,
            5 => 2 * p,
            7 => 4 + 2 * p,
            9 => 68,
            10 | 19 | 20 => 4,
            11..=14 => 1,
            15..=18 | 21 => 2,
            _ => return Err(BAD),
        })
    }

    fn object(&self, kind: At, at: At) -> Result<Object<'_>> {
        Ok(Object { file: self, members: self.members(kind, 0)?.into(), at })
    }
}

#[derive(Clone)]
struct Object<'a> {
    file: &'a File,
    members: std::rc::Rc<[Member]>,
    at: At,
}

impl<'a> Object<'a> {
    fn field(&self, name: &str) -> Option<(&Member, At)> {
        let member = self.members.iter().find(|m| m.name == name)?;
        Some((member, (self.at.0, self.at.1.checked_add(member.offset)?)))
    }

    fn need(&self, name: &str) -> Result<(&Member, At)> {
        self.field(name).ok_or(Error::Unsupported("GR2 type"))
    }

    fn f32(&self, name: &str) -> Result<f32> {
        self.file.at(self.need(name)?.1)?.f32()
    }

    fn u16(&self, name: &str) -> Result<u16> {
        self.file.at(self.need(name)?.1)?.u16()
    }

    fn string(&self, name: &str) -> Result<String> {
        let target = self.file.pointers.get(&self.need(name)?.1).ok_or(BAD)?;
        self.file.text(*target)
    }

    fn vec3(&self, name: &str) -> Result<[f32; 3]> {
        self.file.at(self.need(name)?.1)?.floats()
    }

    /// The start and length of an array field.
    fn list(&self, name: &str) -> Result<(&Member, u32, Option<At>)> {
        let (member, at) = self.need(name)?;
        let count = self.file.at(at)?.u32()?;
        let target = self.file.pointers.get(&after(at, 4)?).copied();
        Ok((member, if target.is_some() { count } else { 0 }, target))
    }

    /// An array of structures, stored in place or through pointers.
    fn array(&self, name: &str) -> Result<Vec<Object<'a>>> {
        let (member, count, target) = self.list(name)?;
        let Some(target) = target else { return Ok(Vec::new()) };
        let members: std::rc::Rc<[Member]> =
            self.file.members(member.of.ok_or(BAD)?, 0)?.into();
        let step = match member.kind {
            4 => self.file.pointer_size,
            3 => self.file.whole(&members, 0)?,
            _ => return Err(BAD),
        };
        // Items without a size would all fit into no bytes at all.
        if step == 0 {
            return Err(BAD);
        }
        let mut out = Vec::new();
        for i in 0..count {
            self.file.spend(1)?;
            let mut at = after(target, i.checked_mul(step).ok_or(BAD)?)?;
            self.file.at(at)?.take(step as usize)?;
            if member.kind == 4 {
                at = *self.file.pointers.get(&at).ok_or(BAD)?;
            }
            out.push(Object { file: self.file, members: members.clone(), at });
        }
        Ok(out)
    }

    /// An array of numbers as floats; `width` is their size in bytes.
    fn numbers(&self, name: &str, width: usize) -> Result<Vec<f32>> {
        let (_, count, target) = self.list(name)?;
        let Some(target) = target else { return Ok(Vec::new()) };
        let size = (count as usize).checked_mul(width).ok_or(BAD)?;
        let bytes = self.file.at(target)?.take(size)?;
        self.file.spend(count as usize)?;
        let mut r = Reader::new(bytes, "GR2");
        (0..count)
            .map(|_| match width {
                1 => r.u8().map(f32::from),
                2 => r.u16().map(f32::from),
                _ => r.f32(),
            })
            .collect()
    }

    fn curve(&self, name: &str, duration: f32, dimension: usize) -> Result<Curve> {
        let (member, at) = self.need(name)?;
        let curve = self.file.object(member.of.ok_or(BAD)?, at)?;
        // Files made by older exporters store the spline as it is.
        if curve.field("Knots").is_some() {
            let degree = self.file.at(curve.need("Degree")?.1)?.u32()? as usize;
            let (knots, controls) = (curve.numbers("Knots", 4)?, curve.numbers("Controls", 4)?);
            return finish(degree, knots, controls, dimension);
        }
        let (_, at) = curve.need("CurveData")?;
        let pointer = |at: At| self.file.pointers.get(&at).copied();
        let kind = pointer(at).ok_or(BAD)?;
        let data = pointer(after(at, self.file.pointer_size)?).ok_or(BAD)?;
        let data = self.file.object(kind, data)?;
        data.unpack(duration, dimension)
    }

    /// Unpack one of the curve encodings, which the header's first byte names.
    fn unpack(&self, duration: f32, dimension: usize) -> Result<Curve> {
        let mut header = self.file.at(self.at)?;
        let (format, degree) = (header.u8()?, usize::from(header.u8()?));
        let constant = |controls| finish(0, vec![0.0], controls, dimension);
        // The top half of a float.
        let knot_scale = || Ok(f32::from_bits(u32::from(self.u16("OneOverKnotScaleTrunc")?) << 16));
        // Knots first, then the controls, `stride` numbers to each knot.
        let split = |mut values: Vec<f32>, stride: usize, scale: f32| {
            let controls = values.split_off(values.len() / (stride + 1));
            (values.into_iter().map(|k| k / scale).collect::<Vec<f32>>(), controls)
        };
        match format {
            0 => {
                let controls = self.numbers("Controls", 4)?;
                let count = controls.len() / dimension;
                let step = duration / count.saturating_sub(1).max(1) as f32;
                finish(degree, (0..count).map(|i| i as f32 * step).collect(), controls, dimension)
            }
            1 => finish(degree, self.numbers("Knots", 4)?, self.numbers("Controls", 4)?, dimension),
            2 => Ok(Curve::default()),
            3 => constant(self.numbers("Controls", 4)?),
            4 | 5 => {
                let mut r = self.file.at(self.need("Controls")?.1)?;
                constant((0..format - 1).map(|_| r.f32()).collect::<Result<_>>()?)
            }
            6 | 7 => {
                let scales = self.numbers("ControlScaleOffsets", 4)?;
                if scales.len() != 2 * dimension {
                    return Err(BAD);
                }
                let values = self.numbers("KnotsControls", if format == 6 { 2 } else { 1 })?;
                let (knots, mut controls) = split(values, dimension, knot_scale()?);
                for (i, c) in controls.iter_mut().enumerate() {
                    *c = *c * scales[i % dimension] + scales[dimension + i % dimension];
                }
                finish(degree, knots, controls, dimension)
            }
            8 | 9 => {
                let values = self.numbers("KnotsControls", if format == 8 { 2 } else { 1 })?;
                let (knots, controls) = split(values, 3, self.f32("OneOverKnotScale")?);
                let table = self.u16("ScaleOffsetTableEntries")?;
                let top = if format == 8 { 0x8000 } else { 0x80 };
                let controls = controls
                    .chunks_exact(3)
                    .flat_map(|c| quaternion([c[0], c[1], c[2]].map(|v| v as u32), top, table))
                    .collect();
                finish(degree, knots, controls, dimension)
            }
            10 | 11 => {
                let (scales, offsets) = (self.vec3("ControlScales")?, self.vec3("ControlOffsets")?);
                let values = self.numbers("KnotsControls", if format == 10 { 2 } else { 1 })?;
                let (knots, mut controls) = split(values, 3, knot_scale()?);
                for (i, c) in controls.iter_mut().enumerate() {
                    *c = *c * scales[i % 3] + offsets[i % 3];
                }
                finish(degree, knots, controls, dimension)
            }
            // One number moves the point along a line.
            16..=18 => {
                let (scales, offsets) = (self.vec3("ControlScales")?, self.vec3("ControlOffsets")?);
                let values = self.numbers("KnotsControls", [4, 2, 1][usize::from(format) - 16])?;
                let scale = if format == 16 { 1.0 } else { knot_scale()? };
                let (knots, controls) = split(values, 1, scale);
                let controls = controls
                    .iter()
                    .flat_map(|c| [0, 1, 2].map(|i| c * scales[i] + offsets[i]))
                    .collect();
                finish(degree, knots, controls, dimension)
            }
            _ => Err(Error::Unsupported("GR2 curve")),
        }
    }
}

fn finish(degree: usize, knots: Vec<f32>, controls: Vec<f32>, dimension: usize) -> Result<Curve> {
    let whole = controls.len() == knots.len() * dimension;
    if degree > 3 || !whole || knots.iter().chain(&controls).any(|v| !v.is_finite()) {
        return Err(BAD);
    }
    Ok(Curve { degree, knots, controls })
}

/// Three packed components of a unit quaternion; the top bits carry the sign of the fourth and
/// which one it is.
fn quaternion(packed: [u32; 3], top: u32, table: u16) -> [f32; 4] {
    const SCALES: [f32; 8] = [
        std::f32::consts::SQRT_2,
        0.707_106_77,
        0.353_553_38,
        0.353_553_38,
        0.353_553_38,
        0.176_776_69,
        0.176_776_69,
        0.176_776_69,
    ];
    const OFFSETS: [f32; 8] = [
        -0.707_106_77,
        -0.353_553_38,
        -0.530_330_06,
        -0.176_776_69,
        0.176_776_69,
        -0.176_776_69,
        -0.088_388_346,
        0.0,
    ];
    let missing = (usize::from(packed[1] & top != 0) << 1) | usize::from(packed[2] & top != 0);
    let mut out = [0.0; 4];
    let mut rest = 1.0;
    for (i, value) in packed.into_iter().enumerate() {
        let axis = (missing + 1 + i) % 4;
        let entry = usize::from(table >> (4 * axis) & 15);
        let sign = if entry & 8 != 0 { -1.0 } else { 1.0 };
        let unit = (value & (top - 1)) as f32 / (top - 1) as f32;
        out[axis] = sign * (unit * SCALES[entry & 7] + OFFSETS[entry & 7]);
        rest -= out[axis] * out[axis];
    }
    let last = rest.max(0.0).sqrt();
    out[missing] = if packed[0] & top != 0 { -last } else { last };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(degree: usize, knots: &[f32], controls: &[f32]) -> Curve {
        finish(degree, knots.into(), controls.into(), controls.len() / knots.len()).unwrap()
    }

    #[test]
    fn curves_interpolate_and_clamp() {
        let line = curve(1, &[0.0, 1.0, 2.0], &[0.0, 10.0, 30.0]);
        for (time, value) in [(-1.0, 0.0), (0.0, 0.0), (0.5, 5.0), (1.5, 20.0), (9.0, 30.0)] {
            assert_eq!(line.sample::<1>(time), Some([value]), "{time}");
        }
        let still = curve(0, &[0.0], &[1.0, 2.0, 3.0]);
        assert_eq!(still.sample::<3>(7.0), Some([1.0, 2.0, 3.0]));
        assert_eq!(Curve::default().sample::<3>(0.0), None);
        // A quadratic whose controls are equal stays there.
        let flat = curve(2, &[0.0, 0.5, 1.0, 1.5], &[4.0; 4]);
        assert_eq!(flat.sample::<1>(0.7), Some([4.0]));
    }

    #[test]
    fn packed_quaternions_are_unit_length() {
        let q = quaternion([0x4000, 0xc000, 0x2000], 0x8000, 0x0000);
        let length: f32 = q.iter().map(|v| v * v).sum();
        assert!((length - 1.0).abs() < 1e-3, "{q:?}");
        assert!(q[2] >= 0.0);
    }

    #[test]
    fn headers_that_lie_are_errors() {
        let mut file = MAGIC_32.to_vec();
        file.resize(200, 0);
        file[32] = 7;
        assert!(parse_clip(&file).is_err());
        file[44] = 72;
        file[48] = 2;
        file[104 + 4] = 250;
        file[104 + 8] = 250;
        assert!(parse_clip(&file).is_err());
        for length in 0..file.len() {
            assert!(parse_clip(&file[..length]).is_err());
        }
    }

    /// Builds a file of one unpacked section.
    #[derive(Default)]
    struct Forge {
        data: Vec<u8>,
        pointers: Vec<[u32; 3]>,
    }

    impl Forge {
        fn put(&mut self, words: &[u32]) -> u32 {
            let at = self.data.len() as u32;
            self.data.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            at
        }

        /// A structure type; the members are (kind, name, type).
        fn kind(&mut self, members: &[(u32, &str, Option<u32>)]) -> u32 {
            let mut names = Vec::new();
            for (_, name, _) in members {
                names.push(self.data.len() as u32);
                self.data.extend(name.bytes().chain([0]));
            }
            let start = self.data.len() as u32;
            for (&(kind, _, of), name) in members.iter().zip(names) {
                let at = self.put(&[kind, 0, 0, 0, 0, 0, 0, 0]);
                self.pointers.push([at + 4, 0, name]);
                self.pointers.extend(of.map(|of| [at + 8, 0, of]));
            }
            self.put(&[0; 9]);
            start
        }

        /// `section` is the packing, the stored bytes, the unpacked size and the two stops.
        fn file(root: [u32; 2], (format, data, raw, stops): (u32, &[u8], u32, [u32; 2]), pointers: &[[u32; 3]]) -> Vec<u8> {
            let mut out = MAGIC_32.to_vec();
            out.resize(32, 0);
            let mut words = |words: &[u32]| out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            words(&[7, 0, 0, 36, 1, 0, root[0], 0, root[1]]);
            let (at, stored) = (32 + 36 + 44, data.len() as u32);
            words(&[format, at, stored, raw, 4, stops[0], stops[1], at + stored, pointers.len() as u32, 0, 0]);
            out.extend(data);
            out.extend(pointers.iter().flatten().flat_map(|w| w.to_le_bytes()));
            out
        }

        fn finish(&self, kind: u32, root: u32) -> Vec<u8> {
            Self::file([kind, root], (0, &self.data, self.data.len() as u32, [0; 2]), &self.pointers)
        }
    }

    #[test]
    fn items_without_a_size_are_an_error() {
        let mut f = Forge::default();
        let empty = f.kind(&[]);
        let item = f.kind(&[(1, "x", Some(empty))]);
        let kind = f.kind(&[(3, "Animations", Some(item))]);
        let root = f.put(&[u32::MAX, 0]);
        f.pointers.push([root + 4, 0, root]);
        assert_eq!(parse_clip(&f.finish(kind, root)), Err(BAD));
    }

    #[test]
    fn types_that_fan_out_run_out_of_budget() {
        let mut f = Forge::default();
        let mut kind = f.kind(&[(10, "x", None); 30]);
        for _ in 0..8 {
            kind = f.kind(&[(1, "x", Some(kind)); 30]);
        }
        assert_eq!(parse_clip(&f.finish(kind, 0)), Err(Error::Limit("GR2")));
    }

    #[test]
    fn a_section_cannot_unpack_past_its_size() {
        let file = Forge::file([0, 0], (2, &[0xff; 3000], 4, [u32::MAX; 2]), &[]);
        assert_eq!(parse_clip(&file), Err(Error::Limit("GR2")));
    }
}
