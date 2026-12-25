//! `.dme` meshes and `.dma` materials. A `.dme` starts with the materials of its `.dma`.
use crate::{
    Result,
    bytes::{Reader, f32s, u32s},
    fail, file_name, limits, name_hash,
    skeleton::{Place, back},
    word,
};

/// What a texture is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Diffuse,
    /// Where the owner's colour goes, by its red.
    TintMask,
    Glow,
}

#[derive(Clone, Copy)]
enum Param {
    Texture(&'static str, Use),
    /// Which of two pieces of clothing wins where they touch.
    Bias,
    ScrollU,
    ScrollV,
    Glow,
    Tint,
    FadeStencil,
    DoubleSided(&'static str),
    /// A value of glass and ghosts, and its place in [`Material::ghost`].
    Ghost(&'static str, usize),
    /// How far a ghost has gone; the client changes it.
    Fade,
}
use Param::*;

const DIFFUSE: Param = Texture("Diffuse", Use::Diffuse);
const MASK: Param = Texture("TintMask", Use::TintMask);
const GLOW: Param = Texture("GlowMap", Use::Glow);
const BOTH: Param = DoubleSided("DoubleSided");
const ONE: Param = DoubleSided("DoubleSidedDefaultFalse");

/// Definitions in the client's `materials_3.xml` that a pack may use, with the values each takes, in
/// the order the game's own files have them. Those with `Skin` bend with joints.
const DEFINITIONS: &[(&str, &[Param])] = &[
    ("SimpleRigid", &[DIFFUSE, ScrollV, ScrollU, Glow, Tint, FadeStencil, ONE]),
    ("SimpleRigidAlphaTest", &[DIFFUSE, ScrollV, ScrollU, Tint, FadeStencil, BOTH]),
    ("GlowRigidAlphaTest", &[ScrollV, ScrollU, GLOW, DIFFUSE, Glow, Tint, FadeStencil, BOTH]),
    ("TintMaskRigidAlphaTest", &[ScrollV, ScrollU, MASK, DIFFUSE, Tint, FadeStencil, BOTH]),
    ("SimpleSkin", &[DIFFUSE, Bias, ScrollV, ScrollU, Glow, Tint, FadeStencil, ONE]),
    ("SimpleSkinAlphaTest", &[DIFFUSE, Bias, ScrollV, ScrollU, Tint, FadeStencil, BOTH]),
    ("GlowSkinAlphaTest", &[GLOW, DIFFUSE, Bias, ScrollV, ScrollU, Glow, Tint, FadeStencil, BOTH]),
    ("TintMaskSkinAlphaTest", &[MASK, DIFFUSE, Bias, ScrollV, ScrollU, Tint, FadeStencil, BOTH]),
    (
        "GhostRigid",
        &[Ghost("ZRange", 0), Ghost("FallOff", 1), Ghost("Intensity", 2), Ghost("Opacity", 3), DIFFUSE, Tint],
    ),
    (
        "GhostSkin",
        &[Fade, Ghost("ZRange", 0), Ghost("FallOff", 1), Ghost("Intensity", 2), Ghost("Opacity", 3), DIFFUSE, Tint],
    ),
];

/// The hash of a material value's name in the shaders.
pub fn param(of: Use) -> u32 {
    name_hash(match of {
        Use::Diffuse => "Diffuse",
        Use::TintMask => "TintMask",
        Use::Glow => "GlowMap",
    })
}

pub const TINT: &str = "TintSemantic";
/// (R) Clear glass.
const GLASS: [f32; 4] = [0.5, 0.0, 0.35, 1.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// The hash of its name; the client looks tints and textures up by place, not by this.
    pub name: u32,
    definition: usize,
    pub textures: Vec<(Use, String)>,
    pub bias: u32,
    pub glow: f32,
    pub scroll: [f32; 2],
    pub tint: [f32; 3],
    pub double_sided: bool,
    /// For glass and ghosts: range, fall-off to the edge, light, and how solid it is.
    pub ghost: [f32; 4],
}

impl Material {
    pub fn new(name: &str, definition: &str, textures: Vec<(Use, String)>) -> Result<Self> {
        let Some(at) = DEFINITIONS.iter().position(|(d, _)| *d == definition) else {
            let known: Vec<&str> = DEFINITIONS.iter().map(|(d, _)| *d).collect();
            return fail(format!("no material definition {definition}; there are {}", known.join(", ")));
        };
        let wants = |u: Use| DEFINITIONS[at].1.iter().any(|p| matches!(p, Texture(_, x) if *x == u));
        for of in [Use::Diffuse, Use::TintMask, Use::Glow] {
            if wants(of) != (textures.iter().filter(|(u, _)| *u == of).count() == 1) {
                return fail(format!("the textures of {name} do not fit {definition} ({of:?})"));
            }
        }
        let double_sided = DEFINITIONS[at].0.contains("AlphaTest");
        let name = name_hash(name);
        Ok(Self {
            name,
            definition: at,
            textures,
            bias: 0,
            glow: 0.0,
            scroll: [0.0; 2],
            tint: [1.0; 3],
            double_sided,
            ghost: GLASS,
        })
    }

    fn skinned(&self) -> bool {
        DEFINITIONS[self.definition].0.contains("Skin")
    }

    fn params(&self) -> &'static [Param] {
        DEFINITIONS[self.definition].1
    }

    fn texture(&self, of: Use) -> Option<&str> {
        self.textures.iter().find(|(u, _)| *u == of).map(|(_, name)| name.as_str())
    }
}

pub fn textures(materials: &[Material]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, name) in materials.iter().flat_map(|m| &m.textures) {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name.to_ascii_lowercase());
        }
    }
    names
}

pub fn write_materials(materials: &[Material]) -> Result<Vec<u8>> {
    if materials.is_empty() || materials.len() > limits::MATERIALS {
        return fail(format!("a mesh takes 1 to {} materials", limits::MATERIALS));
    }
    let names = textures(materials);
    names.iter().try_for_each(|name| file_name(name, &["dds"]))?;
    let mut out = b"DMAT\x01\0\0\0".to_vec();
    u32s(&mut out, [names.iter().map(|n| n.len() as u32 + 1).sum()]);
    names.iter().for_each(|n| out.extend(n.bytes().chain([0])));
    u32s(&mut out, [materials.len() as u32]);
    for material in materials {
        let mut body = Vec::new();
        let params = material.params();
        u32s(&mut body, [name_hash(DEFINITIONS[material.definition].0), params.len() as u32]);
        for param in params {
            let mut put = |name: &str, class: u32, kind: u32, value: &[u8]| {
                u32s(&mut body, [name_hash(name), class, kind, value.len() as u32]);
                body.extend(value);
            };
            let [r, g, b] = material.tint;
            let float = |v: f32| (v + 0.0).to_le_bytes();
            match *param {
                Texture(name, of) => {
                    let file = material.texture(of).unwrap_or_default().to_ascii_uppercase();
                    put(name, 4, 5, &name_hash(&file).to_le_bytes());
                }
                Bias => put("Bias", 0, 2, &material.bias.to_le_bytes()),
                ScrollU => put("ScrollU", 0, 3, &float(material.scroll[0])),
                ScrollV => put("ScrollV", 0, 3, &float(material.scroll[1])),
                Glow => put("Glow", 0, 3, &float(material.glow)),
                Tint => put(TINT, 1, 3, [r, g, b, 1.0].map(float).as_flattened()),
                FadeStencil => put("FadeStencil", 0, 2, &[0; 4]),
                DoubleSided(name) => put(name, 0, 1, &u32::from(material.double_sided).to_le_bytes()),
                Ghost(name, at) => put(name, 0, 3, &float(material.ghost[at])),
                Fade => put("Fade", 0, 3, &[0; 4]),
            }
        }
        u32s(&mut out, [material.name, body.len() as u32]);
        out.extend(body);
    }
    Ok(out)
}

pub fn read_materials(bytes: &[u8]) -> Result<Vec<Material>> {
    let mut r = Reader(bytes);
    r.expect(b"DMAT\x01\0\0\0", "material file")?;
    let size = r.count(limits::MATERIALS * 3 * (limits::NAME + 1), "name letters")?;
    let names: Vec<String> = r
        .take(size)?
        .split(|&b| b == 0)
        .filter(|n| !n.is_empty())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .collect();
    names.iter().try_for_each(|name| file_name(name, &["dds"]))?;
    let mut out = Vec::new();
    for _ in 0..r.count(limits::MATERIALS, "materials")? {
        let (name, size) = (r.u32()?, r.count(4096, "material bytes")?);
        let mut r = Reader(r.take(size)?);
        let definition = r.u32()?;
        let Some(definition) = DEFINITIONS.iter().position(|(d, _)| name_hash(d) == definition) else {
            return fail("this material's definition is not one a pack may use");
        };
        let mut material = Material {
            name,
            definition,
            textures: Vec::new(),
            bias: 0,
            glow: 0.0,
            scroll: [0.0; 2],
            tint: [1.0; 3],
            double_sided: false,
            ghost: GLASS,
        };
        r.u32()?;
        // Only the values are read here. That the rest is right, the comparison in `check` says.
        for param in material.params() {
            r.take(16)?;
            match *param {
                Texture(_, of) => {
                    let hash = r.u32()?;
                    match names.iter().find(|n| name_hash(&n.to_ascii_uppercase()) == hash) {
                        Some(file) => material.textures.push((of, file.clone())),
                        None => return fail("a material names a texture that is not in its list"),
                    }
                }
                Bias => material.bias = r.count(3, "bias")? as u32,
                ScrollU => [material.scroll[0]] = r.floats()?,
                ScrollV => [material.scroll[1]] = r.floats()?,
                Glow => [material.glow] = r.floats()?,
                Tint => {
                    let [r, g, b, _] = r.floats()?;
                    material.tint = [r, g, b];
                }
                FadeStencil => drop(r.u32()?),
                DoubleSided(_) => material.double_sided = r.u32()? != 0,
                Ghost(_, at) => [material.ghost[at]] = r.floats()?,
                Fade => drop(r.u32()?),
            }
        }
        out.push(material);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Blue, green, red, alpha. 128 is neutral, for the shaders double it.
    pub color: [u8; 4],
    /// The fourth weight is what the three leave of 1.
    pub weights: [f32; 3],
    /// Places in [`Draw::bones`].
    pub bones: [u8; 4],
}

/// Triangles drawn in one go, with at most [`limits::PALETTE`] joints.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Draw {
    /// Places in [`Mesh::bones`].
    pub bones: Vec<u16>,
    pub vertices: Vec<Vertex>,
    /// Counted from the draw's own first vertex. Clockwise is the front.
    pub indices: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub draws: Vec<Draw>,
}

/// A joint of whatever skeleton the mesh is shown on, found by its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: u32,
    /// From the model to the joint, at rest.
    pub inverse: Place,
}

impl Bone {
    pub fn new(name: &str, inverse: Place) -> Result<Self> {
        word(name)?;
        Ok(Self { name: name_hash(name), inverse })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub materials: Vec<Material>,
    /// One for each material, in the same order: the file has no other link between them.
    pub parts: Vec<Part>,
    /// Empty for a mesh that does not bend.
    pub bones: Vec<Bone>,
}

const EMPTY: [[f32; 3]; 2] = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];

fn grow(bounds: &mut [[f32; 3]; 2], p: [f32; 3]) {
    for i in 0..3 {
        bounds[0][i] = bounds[0][i].min(p[i]);
        bounds[1][i] = bounds[1][i].max(p[i]);
    }
}

fn apply(p: [f32; 3], place: &Place) -> [f32; 3] {
    [0, 1, 2].map(|j| p[0] * place[0][j] + p[1] * place[1][j] + p[2] * place[2][j] + place[3][j])
}

impl Mesh {
    pub fn needs(&self) -> Vec<String> {
        textures(&self.materials)
    }

    /// `of` is the number of the material of each part.
    fn valid(&self, of: &[u32]) -> Result<()> {
        let draws = || self.parts.iter().flat_map(|p| &p.draws);
        if self.parts.is_empty() || self.parts.len() > limits::MATERIALS || draws().count() > limits::DRAWS {
            return fail("a mesh needs at least one part, and not so many");
        }
        if self.bones.len() > limits::JOINTS {
            return fail("too many joints");
        }
        for (part, of) in self.parts.iter().zip(of) {
            let vertices: usize = part.draws.iter().map(|d| d.vertices.len()).sum();
            let indices: usize = part.draws.iter().map(|d| d.indices.len()).sum();
            if vertices > limits::VERTICES || indices > limits::TRIANGLES * 3 {
                return fail(format!(
                    "a part has {vertices} points and {} triangles; the most is {} and {}",
                    indices / 3,
                    limits::VERTICES,
                    limits::TRIANGLES
                ));
            }
            let Some(material) = self.materials.get(*of as usize) else { return fail("a part without a material") };
            if material.skinned() == self.bones.is_empty() {
                return fail("a mesh that bends needs a Skin material, and one that does not a Rigid one");
            }
        }
        for draw in draws() {
            if draw.vertices.is_empty() || draw.indices.is_empty() || draw.indices.len() % 3 != 0 {
                return fail("a mesh is made of whole triangles");
            }
            if draw.indices.iter().any(|&i| usize::from(i) >= draw.vertices.len()) {
                return fail("a triangle names a point that is not there");
            }
            if draw.bones.is_empty() != self.bones.is_empty()
                || draw.bones.len() > limits::PALETTE
                || draw.bones.iter().any(|&b| usize::from(b) >= self.bones.len())
            {
                return fail("a triangle group names joints that are not there");
            }
            for v in &draw.vertices {
                let floats = v.position.iter().chain(&v.normal).chain(&v.uv).chain(&v.weights);
                if floats.clone().any(|f| !f.is_finite() || f.abs() > limits::SIZE) {
                    return fail("a point is too far out");
                }
                let sum: f32 = v.weights.iter().sum();
                let weighed = v.weights.iter().all(|w| (0.0..=1.0).contains(w)) && sum <= 1.001;
                if !self.bones.is_empty() && !(weighed && v.bones.iter().all(|&b| usize::from(b) < draw.bones.len())) {
                    return fail("a point hangs on joints that are not there");
                }
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        if self.parts.len() != self.materials.len() {
            return fail("a mesh needs one part for each material");
        }
        self.valid(&(0..self.parts.len() as u32).collect::<Vec<_>>())?;
        let first = self.parts.iter().scan(0, |next, part| Some(std::mem::replace(next, *next + part.draws.len() as u32)));
        self.bytes(&first.collect::<Vec<_>>())
    }

    /// The file, with this number in front of each part: that of its first group of triangles. The
    /// first release of fr-models took it for the number of a material.
    fn bytes(&self, numbers: &[u32]) -> Result<Vec<u8>> {
        let materials = write_materials(&self.materials)?;
        let skinned = !self.bones.is_empty();
        let mut out = b"DMOD\x03\0\0\0".to_vec();
        u32s(&mut out, [materials.len() as u32]);
        out.extend(materials);

        let mut whole = EMPTY;
        let mut each = vec![EMPTY; self.bones.len()];
        for draw in self.parts.iter().flat_map(|p| &p.draws) {
            for v in &draw.vertices {
                grow(&mut whole, v.position);
                let [a, b, c] = v.weights;
                for (slot, weight) in v.bones.iter().zip([a, b, c, 1.0 - a - b - c]) {
                    if skinned && weight > 0.001 {
                        let bone = usize::from(draw.bones[usize::from(*slot)]);
                        grow(&mut each[bone], apply(v.position, &self.bones[bone].inverse));
                    }
                }
            }
        }
        f32s(&mut out, whole.as_flattened());

        u32s(&mut out, [self.parts.len() as u32]);
        for (part, number) in self.parts.iter().zip(numbers) {
            let count = |f: fn(&Draw) -> usize| part.draws.iter().map(f).sum::<usize>() as u32;
            let (stride, palette) = if skinned { (52, limits::PALETTE as u32) } else { (36, 0) };
            let (vertices, indices) = (count(|d| d.vertices.len()), count(|d| d.indices.len()));
            let draws = part.draws.len() as u32;
            u32s(&mut out, [*number, draws, palette, u32::MAX, stride, vertices, 2, indices]);
            for v in part.draws.iter().flat_map(|d| &d.vertices) {
                f32s(&mut out, &v.position);
                if skinned {
                    f32s(&mut out, &v.weights);
                    out.extend(v.bones);
                }
                f32s(&mut out, &v.normal);
                out.extend(v.color);
                f32s(&mut out, &v.uv);
            }
            let mut first = 0;
            for draw in &part.draws {
                draw.indices.iter().for_each(|i| out.extend((first + i).to_le_bytes()));
                first += draw.vertices.len() as u16;
            }
        }

        u32s(&mut out, [self.parts.iter().map(|p| p.draws.len() as u32).sum()]);
        let mut palette = 0;
        for part in &self.parts {
            let (mut vertex, mut index) = (0, 0);
            for draw in &part.draws {
                let [bones, vertices, indices] =
                    [draw.bones.len(), draw.vertices.len(), draw.indices.len()].map(|n| n as u32);
                u32s(&mut out, [u32::MAX, palette, bones, 0, bones, vertex, vertices, index, indices]);
                (palette, vertex, index) = (palette + bones, vertex + vertices, index + indices);
            }
        }
        u32s(&mut out, [palette]);
        for draw in self.parts.iter().flat_map(|p| &p.draws) {
            for (slot, bone) in draw.bones.iter().enumerate() {
                out.extend(bone.to_le_bytes());
                out.extend((slot as u16).to_le_bytes());
            }
        }
        u32s(&mut out, [self.bones.len() as u32]);
        self.bones.iter().for_each(|b| f32s(&mut out, b.inverse.as_flattened()));
        for bounds in each {
            f32s(&mut out, if bounds == EMPTY { &[0.0; 6] } else { bounds.as_flattened() });
        }
        u32s(&mut out, self.bones.iter().map(|b| b.name));
        // No body zones: what a piece hides on its wearer is said by its actor.
        u32s(&mut out, [0]);
        Ok(out)
    }

    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::numbered(bytes).map(|(mesh, _)| mesh)
    }

    /// Whether the first release of fr-models takes this file.
    pub(crate) fn is_old(bytes: &[u8]) -> bool {
        let same = |(mesh, of): (Self, Vec<u32>)| mesh.valid(&of).is_ok() && mesh.bytes(&of).is_ok_and(|again| again == bytes);
        Self::numbered(bytes).is_ok_and(same)
    }

    fn numbered(bytes: &[u8]) -> Result<(Self, Vec<u32>)> {
        let mut r = Reader(bytes);
        r.expect(b"DMOD\x03\0\0\0", "mesh")?;
        let size = r.count(64 << 10, "material bytes")?;
        let materials = read_materials(r.take(size)?)?;
        r.floats::<6>()?;
        type Raw = (usize, Vec<Vertex>, Vec<u16>);
        let (mut raw, mut numbers): (Vec<Raw>, _) = (Vec::new(), Vec::new());
        for _ in 0..r.count(limits::MATERIALS, "parts")? {
            numbers.push(r.u32()?);
            let draws = r.count(limits::DRAWS, "triangle groups")?;
            r.take(8)?;
            let skinned = match r.u32()? {
                52 => true,
                36 => false,
                _ => return fail("not a mesh this tool knows"),
            };
            let vertices = r.count(limits::VERTICES, "points")?;
            r.u32()?;
            let indices = r.count(limits::TRIANGLES * 3, "corners")?;
            let mut read = Vec::new();
            for _ in 0..vertices {
                let position = r.floats()?;
                let (mut weights, mut bones) = ([1.0, 0.0, 0.0], [0; 4]);
                if skinned {
                    weights = r.floats()?;
                    bones = [r.u8()?, r.u8()?, r.u8()?, r.u8()?];
                }
                let normal = r.floats()?;
                let color = [r.u8()?, r.u8()?, r.u8()?, r.u8()?];
                read.push(Vertex { position, normal, uv: r.floats()?, color, weights, bones });
            }
            raw.push((draws, read, (0..indices).map(|_| r.u16()).collect::<Result<_>>()?));
        }
        let mut calls = Vec::new();
        for _ in 0..r.count(limits::DRAWS, "triangle groups")? {
            r.take(16)?;
            let bones = r.count(limits::PALETTE, "joints in one group")?;
            r.u32()?;
            let vertices = r.count(limits::VERTICES, "points")?;
            r.u32()?;
            calls.push((bones, vertices, r.count(limits::TRIANGLES * 3, "corners")?));
        }
        let palette = r.count(limits::DRAWS * limits::PALETTE, "joint places")?;
        let mut palette = (0..palette).map(|_| Ok((r.u16()?, r.u16()?).0)).collect::<Result<Vec<_>>>()?.into_iter();
        let mut calls = calls.into_iter();
        let mut parts = Vec::new();
        for (draws, vertices, indices) in raw {
            let (mut v, mut i) = (0, 0);
            let mut part = Part { draws: Vec::new() };
            for (bones, points, corners) in calls.by_ref().take(draws) {
                let (Some(own), Some(run)) = (vertices.get(v..v + points), indices.get(i..i + corners)) else {
                    return fail("a triangle group reaches past its part");
                };
                let local = |x: &u16| usize::from(*x).checked_sub(v).map(|x| x as u16);
                let Some(indices) = run.iter().map(local).collect() else {
                    return fail("a triangle names a point of another group");
                };
                part.draws.push(Draw { bones: palette.by_ref().take(bones).collect(), vertices: own.into(), indices });
                (v, i) = (v + points, i + corners);
            }
            parts.push(part);
        }
        let count = r.count(limits::JOINTS, "joints")?;
        let places = (0..count)
            .map(|_| Ok([r.floats()?, r.floats()?, r.floats()?, r.floats()?]))
            .collect::<Result<Vec<Place>>>()?;
        r.take(count * 24)?;
        let bones = places.into_iter().map(|inverse| Ok(Bone { name: r.u32()?, inverse })).collect::<Result<_>>()?;
        Ok((Self { materials, parts, bones }, numbers))
    }
}

/// The joints of a skeleton as a mesh wants them.
pub fn bones(joints: &[crate::skeleton::Joint]) -> Result<Vec<Bone>> {
    let places = crate::skeleton::world(joints);
    joints.iter().zip(places).map(|(joint, place)| Bone::new(&joint.name, back(&place))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first release read the number in front of a part as that of its material.
    #[test]
    fn what_the_first_release_takes_is_taken_and_the_rest_is_newer() {
        let corner = |x, y| Vertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], uv: [x, y], color: [128; 4], weights: [1.0, 0.0, 0.0], bones: [0; 4] };
        let draw = Draw { vertices: vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0)], indices: vec![0, 1, 2], ..Default::default() };
        let part = |draws| Part { draws: vec![draw.clone(); draws] };
        let material = |name: &str| Material::new(name, "SimpleRigid", vec![(Use::Diffuse, "a.dds".into())]).unwrap();
        let mesh = |materials: &[&str], parts: &[usize]| Mesh {
            materials: materials.iter().copied().map(material).collect(),
            parts: parts.iter().copied().map(part).collect(),
            bones: Vec::new(),
        };
        let newer = |bytes: &[u8]| crate::check("a.dme", bytes).map(|_| crate::is_newer("a.dme", bytes)).ok();
        assert_eq!(newer(&mesh(&["a", "b"], &[1, 1]).write().unwrap()), Some(false));
        assert_eq!(newer(&mesh(&["a", "b"], &[1, 2]).write().unwrap()), Some(false));
        assert_eq!(newer(&mesh(&["a", "b"], &[2, 1]).write().unwrap()), Some(true));
        // As the first release wrote them: two parts of one material, and the second material's number.
        assert_eq!(newer(&mesh(&["a"], &[1, 1]).bytes(&[0, 0]).unwrap()), Some(false));
        assert_eq!(newer(&mesh(&["a", "b"], &[2, 1]).bytes(&[0, 1]).unwrap()), Some(false));
        assert_eq!(newer(&mesh(&["a"], &[1, 1]).bytes(&[0, 1]).unwrap()), None);
    }
}
