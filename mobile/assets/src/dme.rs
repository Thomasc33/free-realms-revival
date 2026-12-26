//! `DMOD` models with their embedded `DMAT` materials, and `DSKE` skeletons.
//!
//! The vertex layouts are the `InputLayout` rows of the client's `materials_3.xml`; which one a
//! mesh uses follows from its material definition and its stride. The skinning tail (draw calls,
//! bone map, inverse bind matrices, bounds, bone name hashes) was read from the files.
use crate::{Error, Reader, Result, name_hash};
use std::collections::HashMap;

/// Body zones that clothing hides, by the bit the `.adr` files use: the `Zone` ids of the client's
/// `Resources/OcclusionZones.xml`, which says they never change.
const ZONES: [&str; 30] = [
    "FOS_ears",
    "FOS_neck",
    "FOS_clavicle",
    "FOS_sternum",
    "FOS_bust",
    "FOS_back_upper",
    "FOS_chest_upper",
    "FOS_chest_lower",
    "FOS_shoulder_right",
    "FOS_bicep_right",
    "FOS_forearm_right",
    "FOS_shoulder_left",
    "FOS_bicep_left",
    "FOS_forearm_left",
    "FOS_wrists",
    "FOS_hands",
    "FOS_waist_upper",
    "FOS_waist_lower",
    "FOS_hips",
    "FOS_thighs",
    "FOS_knees",
    "FOS_shins",
    "FOS_ankles",
    "FOS_feet",
    "FOS_Sleeves",
    "FOS_Pantlegs",
    "FOS_shirt_hoodie",
    "FOS_shirt_sleeves",
    "FOS_shirt_collar",
    "FOS_pants_length",
];

/// Material parameter hashes, by what they do in the client's shaders.
pub mod param {
    pub const DIFFUSE: u32 = 0xcdc7_5f30;
    pub const TINT_MASK: u32 = 0x0a24_4ba1;
    /// Second texture of the `DualTexture*` materials, blended over the first by its alpha.
    pub const OVERLAY: u32 = 0xad49_7645;
    pub const TINT: u32 = 0xcb81_9a61;
    pub const WATERFALL: u32 = 0x35ea_75c5;
    pub const LIGHT_BEAM: u32 = 0x791a_f636;
    /// See [`super::Beam`].
    pub const DENSITY: u32 = 0x45e6_9526;
    pub const INTENSITY: u32 = 0xf658_4261;
    pub const FALL_OFF: u32 = 0x6828_e89a;
    pub const Z_RANGE: u32 = 0x3b1b_feb9;
}

/// How a material is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Opaque,
    /// Discards texels below the client's alpha threshold.
    Cutout,
    Blend,
    Additive,
    Water,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    ClrNrmUv,
    ClrNrmUv2,
    BumpUv,
    ClrNrmUvSkin,
    ClrNrmUv2Skin,
    BumpUvSkin,
}

/// Definitions whose name does not say how to draw them.
const KINDS: &[(&str, Kind)] = &[
    ("Water", Kind::Water),
    ("WaterRigidSkin", Kind::Water),
    ("Waterfall", Kind::Blend),
    ("LightBeam", Kind::Additive),
    ("LightBeamSkin", Kind::Additive),
    ("Crystal", Kind::Blend),
    ("CrystalSkin", Kind::Blend),
    ("GhostRigid", Kind::Blend),
    ("GhostSkin", Kind::Blend),
    ("GlassRigid", Kind::Blend),
    ("GlassRigidDepth", Kind::Blend),
    ("HologramRigid", Kind::Blend),
    ("HologramSkin", Kind::Blend),
    ("BubbleRigid", Kind::Blend),
    ("BubbleSkin", Kind::Blend),
    ("SimpleRigidAlphaBlend", Kind::Blend),
    ("SimpleSkinAlphaBlend", Kind::Blend),
    ("SimpleRigidAlphaScreen", Kind::Additive),
    ("SimpleSkinAlphaScreen", Kind::Additive),
    ("SimpleRigidAlphaTest", Kind::Cutout),
    ("GlowRigidAlphaTest", Kind::Cutout),
    ("SpecRigidAlphaTest", Kind::Cutout),
    ("SpecGlowRigidAlphaTest", Kind::Cutout),
    ("SwayRigidAlphaTest", Kind::Cutout),
    ("TintMaskRigidAlphaTest", Kind::Cutout),
    ("TintMaskSpecRigidAlphaTest", Kind::Cutout),
    ("SimpleSkinAlphaTest", Kind::Cutout),
    ("GlowSkinAlphaTest", Kind::Cutout),
    ("SpecSkinAlphaTest", Kind::Cutout),
    ("SpecGlowSkinAlphaTest", Kind::Cutout),
    ("TintMaskSkinAlphaTest", Kind::Cutout),
    ("TintMaskSpecSkinAlphaTest", Kind::Cutout),
    ("GlowTintMaskSkinAlphaTest", Kind::Cutout),
];

/// Where a material's tint colour applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintBy {
    Everywhere,
    /// By the diffuse texture's alpha.
    DiffuseAlpha,
    /// By the red of the [`param::TINT_MASK`] texture.
    Mask,
    /// By the diffuse texture's alpha, with [`param::OVERLAY`] blended on top.
    Overlay,
}

const TINTS: &[(&str, TintBy)] = &[
    ("TintMaskRigid", TintBy::DiffuseAlpha),
    ("TintMaskSkin", TintBy::DiffuseAlpha),
    ("TintMaskGlowSkin", TintBy::DiffuseAlpha),
    ("TintMaskRigidAlphaTest", TintBy::Mask),
    ("TintMaskSpecRigidAlphaTest", TintBy::Mask),
    ("TintMaskSkinAlphaTest", TintBy::Mask),
    ("TintMaskSpecSkinAlphaTest", TintBy::Mask),
    ("GlowTintMaskSkinAlphaTest", TintBy::Mask),
    ("DualTextureRigid", TintBy::Overlay),
    ("DualTextureRigidNoShadow", TintBy::Overlay),
    ("DualTextureRigidGlow", TintBy::Overlay),
    ("DualTextureRigidGlowNoShadow", TintBy::Overlay),
    ("DualTextureRigidAlpha", TintBy::Overlay),
    ("DualTextureSpecRigid", TintBy::Overlay),
    ("DualTextureEnvRigid", TintBy::Overlay),
    ("DualTextureSkin", TintBy::Overlay),
    ("DualTextureSkin2UV", TintBy::Overlay),
    ("DualTextureSkin2UVGlow", TintBy::Overlay),
    ("DualTextureSpecSkin", TintBy::Overlay),
    ("DualTextureEnvSkin", TintBy::Overlay),
];

/// Those whose light ends softly before other things, by `Z_RANGE`.
const BEAMS: [&str; 2] = ["LightBeam", "LightBeamSkin"];

/// How a light beam shines, as the client's `LightBeam_Def.fxo` has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beam {
    /// How soon it grows with the distance from the camera, per metre.
    pub density: f32,
    pub intensity: f32,
    /// How much faster than its slope it fades towards its outline.
    pub fall_off: f32,
    /// Metres over which it fades before it meets the ground; 0 for a hard edge.
    pub z_range: f32,
}

impl Default for Beam {
    /// The shader's own values.
    fn default() -> Self {
        Self { density: 0.25, intensity: 1.0, fall_off: 1.0, z_range: 1.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub definition: u32,
    /// (parameter hash, texture name)
    pub textures: Vec<(u32, String)>,
    pub tint: [f32; 3],
    pub beam: Beam,
}

impl Material {
    pub fn kind(&self) -> Kind {
        let named = |(name, _): &&(&str, Kind)| name_hash(name) == self.definition;
        KINDS.iter().find(named).map_or(Kind::Opaque, |(_, kind)| *kind)
    }

    /// Whether it casts a shadow: these have no `Depth` style in the client's `materials_3.xml`.
    pub fn shades(&self) -> bool {
        let names = ["SimpleRigidNoShadow", "DualTextureRigidNoShadow", "DualTextureRigidGlowNoShadow"];
        !names.iter().any(|name| name_hash(name) == self.definition)
    }

    pub fn tint_by(&self) -> TintBy {
        let named = |(name, _): &&(&str, TintBy)| name_hash(name) == self.definition;
        TINTS.iter().find(named).map_or(TintBy::Everywhere, |(_, by)| *by)
    }

    pub fn texture(&self, param: u32) -> Option<&str> {
        self.textures.iter().find(|(p, _)| *p == param).map(|(_, name)| name.as_str())
    }

    fn bumped(&self) -> bool {
        ["SpecGlowBumpRigid", "SpecGlowBumpSkin"].iter().any(|n| name_hash(n) == self.definition)
    }
}

/// (R) The longest real name has 85 letters.
const MAX_NAME: usize = 255;

/// Read a `DMAT` block, which is also the whole of a `.dma` file.
pub fn parse_materials(bytes: &[u8]) -> Result<Vec<Material>> {
    let mut r = Reader::new(bytes, "DMAT");
    r.magic(b"DMAT")?;
    match r.u32()? {
        1 => {}
        version => return Err(Error::Version("DMAT", version)),
    }
    let names = r.count(1)?;
    let names: Vec<String> = r
        .take(names)?
        .split(|&b| b == 0)
        .filter(|name| !name.is_empty())
        .map(crate::reader::latin1)
        .collect();
    // Every texture gets a copy of its name.
    if names.iter().any(|name| name.len() > MAX_NAME) {
        return Err(Error::Limit("DMAT name"));
    }
    // Where two names have the same hash the first one counts.
    let by_hash: HashMap<u32, &String> =
        names.iter().rev().map(|n| (name_hash(&n.to_ascii_uppercase()), n)).collect();
    let mut materials = Vec::new();
    for _ in 0..r.count(16)? {
        r.u32()?; // material name hash
        let size = r.count(1)?;
        let mut r = Reader::new(r.take(size)?, "DMAT");
        let definition = r.u32()?;
        let mut material = Material { definition, textures: Vec::new(), tint: [1.0; 3], beam: Beam::default() };
        for _ in 0..r.count(16)? {
            let (hash, _class, kind) = (r.u32()?, r.u32()?, r.u32()?);
            let size = r.count(1)?;
            let mut value = Reader::new(r.take(size)?, "DMAT");
            if kind == 5 {
                let texture = value.u32()?;
                if let Some(&name) = by_hash.get(&texture) {
                    material.textures.push((hash, name.clone()));
                }
            } else if hash == param::TINT {
                material.tint = value.floats()?;
            } else if let Some(slot) = match hash {
                param::DENSITY => Some(&mut material.beam.density),
                param::INTENSITY => Some(&mut material.beam.intensity),
                param::FALL_OFF => Some(&mut material.beam.fall_off),
                param::Z_RANGE => Some(&mut material.beam.z_range),
                _ => None,
            } {
                let [number] = value.floats()?;
                // The shader's own limits end at 10.
                *slot = if number.is_finite() { number.clamp(0.0, 16.0) } else { *slot };
            }
        }
        if !BEAMS.iter().any(|name| name_hash(name) == definition) {
            material.beam.z_range = 0.0;
        }
        materials.push(material);
    }
    Ok(materials)
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
    /// RGBA; 128 is neutral, as the shaders double it.
    pub color: [u8; 4],
    pub weights: [f32; 3],
    /// Slots of the [`Draw::bones`] of the draw the vertex belongs to.
    pub bones: [u8; 4],
}

/// A run of triangles that can be hidden on its own (a body part under clothing) and that has its
/// own bone palette.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Draw {
    /// The body zones this run shows, as bits of the `.adr` files' masks. 0 is never hidden.
    pub zones: u32,
    pub first_index: usize,
    pub index_count: usize,
    pub first_vertex: usize,
    pub vertex_count: usize,
    /// The model bone in each palette slot. The vertices' bone indices are slots.
    pub bones: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    pub material: usize,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<Draw>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    /// `name_hash` of the skeleton bone's name.
    pub name: u32,
    /// Rows of the inverse bind matrix; the last is the translation.
    pub inverse_bind: [[f32; 3]; 4],
    /// The room of what it moves, least and greatest corner, as the bone sees it.
    pub room: [[f32; 3]; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub materials: Vec<Material>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub meshes: Vec<Mesh>,
    pub bones: Vec<Bone>,
}

fn layout(material: Option<&Material>, stride: usize) -> Result<Layout> {
    let bumped = material.is_some_and(Material::bumped);
    Ok(match stride {
        36 => Layout::ClrNrmUv,
        44 if bumped => Layout::BumpUv,
        44 => Layout::ClrNrmUv2,
        52 => Layout::ClrNrmUvSkin,
        60 if bumped => Layout::BumpUvSkin,
        60 => Layout::ClrNrmUv2Skin,
        _ => return Err(Error::Unsupported("DME vertex layout")),
    })
}

fn vertex(r: &mut Reader, layout: Layout) -> Result<Vertex> {
    use Layout::*;
    let mut v = Vertex { color: [128, 128, 128, 255], weights: [1.0, 0.0, 0.0], ..Vertex::default() };
    v.position = r.floats()?;
    if matches!(layout, ClrNrmUvSkin | ClrNrmUv2Skin | BumpUvSkin) {
        v.weights = r.floats()?;
        // In the order of the weights, unlike the colours.
        let b = r.take(4)?;
        v.bones = [b[0], b[1], b[2], b[3]];
    }
    v.normal = r.floats()?;
    if matches!(layout, BumpUv | BumpUvSkin) {
        r.take(12)?; // tangent
    } else {
        let c = r.take(4)?;
        v.color = [c[2], c[1], c[0], c[3]];
    }
    v.uv = r.floats()?;
    v.uv2 = v.uv;
    if matches!(layout, ClrNrmUv2 | ClrNrmUv2Skin) {
        v.uv2 = r.floats()?;
    }
    Ok(v)
}

pub fn parse_model(bytes: &[u8]) -> Result<Model> {
    let mut r = Reader::new(bytes, "DME");
    r.magic(b"DMOD")?;
    let version = r.u32()?;
    if !(2..=3).contains(&version) {
        return Err(Error::Version("DME", version));
    }
    let size = r.count(1)?;
    let materials = parse_materials(r.take(size)?)?;
    let (min, max) = (r.floats()?, r.floats()?);
    // Version 2 has one mesh per material and does not store the count.
    let count = if version == 3 { r.count(32)? } else { materials.len() };
    let mut meshes = Vec::new();
    for _ in 0..count {
        let material = r.u32()? as usize;
        r.take(12)?; // draw call offset, draw call count, bone map size
        let (stride, vertices) = (r.u32()? as usize, r.u32()? as usize);
        let (index_size, indices) = (r.u32()? as usize, r.u32()? as usize);
        let layout = layout(materials.get(material), stride)?;
        let size = stride.checked_mul(vertices).ok_or(Error::Limit("DME"))?;
        let mut data = Reader::new(r.take(size)?, "DME");
        let vertices = (0..vertices).map(|_| vertex(&mut data, layout)).collect::<Result<Vec<_>>>()?;
        let size = index_size.checked_mul(indices).ok_or(Error::Limit("DME"))?;
        let data = r.take(size)?;
        let indices: Vec<u32> = match index_size {
            2 => data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]).into()).collect(),
            4 => data.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
            _ => return Err(Error::Unsupported("DME index size")),
        };
        if indices.iter().any(|&i| i as usize >= vertices.len()) {
            return Err(Error::Invalid("DME index"));
        }
        meshes.push(Mesh { material, vertices, indices, draws: Vec::new() });
    }
    // The geometry above is complete without the tail, so a tail we cannot read (older exports
    // have none) costs the skinning, not the model.
    let bones = skinning(&mut r, &mut meshes).unwrap_or_default();
    for mesh in &mut meshes {
        if mesh.draws.is_empty() {
            mesh.draws = vec![Draw {
                index_count: mesh.indices.len(),
                vertex_count: mesh.vertices.len(),
                ..Draw::default()
            }];
        }
    }
    Ok(Model { materials, min, max, meshes, bones })
}

/// The zones a model's own numbering means: `names` has the hash of the zone of each bit.
fn zones(part: usize, names: &[u32]) -> u32 {
    if part as u32 == u32::MAX {
        return 0;
    }
    let of = |&name: &u32| ZONES.iter().position(|z| name_hash(z) == name);
    let shown = names.iter().take(32).enumerate().filter(|(bit, _)| part >> bit & 1 == 1);
    shown.filter_map(|(_, name)| of(name)).fold(0, |zones, zone| zones | 1 << zone)
}

/// The tail: draw calls, bone map, bones, zone names. Draw calls name no mesh; they come in mesh order and
/// restart at index 0 with each one.
fn skinning(r: &mut Reader, meshes: &mut [Mesh]) -> Result<Vec<Bone>> {
    let mut calls = Vec::new();
    for _ in 0..r.count(36)? {
        let mut words = [0; 9];
        for word in &mut words {
            *word = r.u32()?;
        }
        calls.push(words.map(|w| w as usize));
    }
    let map = (0..r.count(4)?).map(|_| Ok((r.u16()?, r.u16()?))).collect::<Result<Vec<_>>>()?;
    let count = r.count(48 + 24 + 4)?;
    let matrices = (0..count)
        .map(|_| Ok([r.floats()?, r.floats()?, r.floats()?, r.floats()?]))
        .collect::<Result<Vec<[[f32; 3]; 4]>>>()?;
    let rooms = (0..count).map(|_| Ok([r.floats()?, r.floats()?])).collect::<Result<Vec<[[f32; 3]; 2]>>>()?;
    let bones = matrices
        .into_iter()
        .zip(rooms)
        .map(|(inverse_bind, room)| Ok(Bone { name: r.u32()?, inverse_bind, room }))
        .collect::<Result<Vec<_>>>()?;
    // Without the names nothing can be hidden, which is no reason to lose the skinning.
    let names = r.count(4).and_then(|n| (0..n).map(|_| r.u32()).collect::<Result<Vec<_>>>()).unwrap_or_default();

    let mut draws: Vec<Vec<Draw>> = vec![Vec::new(); meshes.len()];
    let mut mesh = 0;
    for call in calls {
        let [part, first_bone, bone_count, _, _, first_vertex, vertex_count, first_index, index_count] = call;
        if first_index == 0 && !draws.get(mesh).is_none_or(Vec::is_empty) {
            mesh += 1;
        }
        let target = meshes.get(mesh).ok_or(Error::Invalid("DME draw call"))?;
        if first_index + index_count > target.indices.len()
            || first_vertex + vertex_count > target.vertices.len()
            // A slot is one byte, and the most a real draw has is 24.
            || first_bone < map.len() && bone_count > 256
        {
            return Err(Error::Invalid("DME draw call"));
        }
        // Rigid meshes leave the bone range empty or unset.
        let range = map.get(first_bone..first_bone.saturating_add(bone_count)).unwrap_or_default();
        let mut bones = Vec::new();
        for &(bone, slot) in range {
            let slot = usize::from(slot);
            // A vertex names its slot in one byte.
            if usize::from(bone) >= count || slot > usize::from(u8::MAX) {
                return Err(Error::Invalid("DME bone map"));
            }
            bones.resize(bones.len().max(slot + 1), 0);
            bones[slot] = bone;
        }
        let zones = zones(part, &names);
        draws[mesh].push(Draw { zones, first_index, index_count, first_vertex, vertex_count, bones });
    }
    // Draws share nothing. If they could, each would cost its whole mesh again.
    for (mesh, draws) in meshes.iter().zip(&draws) {
        let vertices: usize = draws.iter().map(|d| d.vertex_count).sum();
        let indices: usize = draws.iter().map(|d| d.index_count).sum();
        if vertices > mesh.vertices.len() || indices > mesh.indices.len() {
            return Err(Error::Invalid("DME draw call"));
        }
    }
    for (mesh, draws) in meshes.iter_mut().zip(draws) {
        mesh.draws = draws;
    }
    Ok(bones)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    /// Rows of the bind transform relative to the parent; the last is the translation.
    pub local: [[f32; 3]; 4],
}

/// Read a `.dsk` skeleton. Parents come before their children.
pub fn parse_skeleton(bytes: &[u8]) -> Result<Vec<Joint>> {
    let mut r = Reader::new(bytes, "DSK");
    r.magic(b"DSKE")?;
    match r.u32()? {
        2 => {}
        version => return Err(Error::Version("DSK", version)),
    }
    let size = r.count(1)?;
    let names = r.take(size)?;
    let mut joints = Vec::new();
    for i in 0..r.count(8)? {
        let name = names.get(r.u32()? as usize..).ok_or(Error::Invalid("DSK name"))?;
        let name = Reader::new(name, "DSK").string()?;
        // Joints may name the same text, and each gets a copy.
        if name.len() > MAX_NAME {
            return Err(Error::Limit("DSK name"));
        }
        let (parent, _child) = (r.u16()?, r.u16()?);
        let parent = (parent != u16::MAX).then_some(usize::from(parent));
        if parent.is_some_and(|p| p >= i) {
            return Err(Error::Invalid("DSK parent"));
        }
        joints.push(Joint { name, parent, local: Default::default() });
    }
    for joint in &mut joints {
        joint.local = [r.floats()?, r.floats()?, r.floats()?, r.floats()?];
    }
    Ok(joints)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(out: &mut Vec<u8>, words: &[u32]) {
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    }

    fn floats(out: &mut Vec<u8>, floats: &[f32]) {
        out.extend(floats.iter().flat_map(|f| f.to_le_bytes()));
    }

    fn materials() -> Vec<u8> {
        let mut out = b"DMAT".to_vec();
        words(&mut out, &[1, 6]);
        out.extend(b"a.dds\0");
        let texture = [param::DIFFUSE, 4, 5, 4, name_hash("A.DDS")];
        words(&mut out, &[1, 7, 8 + 20 + 32 + 20, name_hash("SimpleRigidAlphaTest"), 3]);
        words(&mut out, &texture);
        words(&mut out, &[param::TINT, 1, 3, 16]);
        floats(&mut out, &[0.5, 0.25, 1.0, 1.0]);
        words(&mut out, &[param::FALL_OFF, 0, 3, 4]);
        floats(&mut out, &[3.0]);
        out
    }

    fn model(index: u16) -> Vec<u8> {
        let mut out = b"DMOD".to_vec();
        let materials = materials();
        words(&mut out, &[3, materials.len() as u32]);
        out.extend(materials);
        floats(&mut out, &[-1.0, -1.0, -1.0, 1.0, 1.0, 1.0]);
        words(&mut out, &[1, 0, 1, 0, u32::MAX, 36, 1, 2, 3]);
        floats(&mut out, &[1.0, 2.0, 3.0, 0.0, 1.0, 0.0]);
        out.extend([10, 20, 30, 40]);
        floats(&mut out, &[0.5, 0.75]);
        for i in [0, 0, index] {
            out.extend(i.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_rigid_model_reads_without_a_skinning_tail() {
        let model = parse_model(&model(0)).unwrap();
        assert_eq!(model.materials[0].kind(), Kind::Cutout);
        assert_eq!(model.materials[0].texture(param::DIFFUSE), Some("a.dds"));
        assert_eq!(model.materials[0].tint, [0.5, 0.25, 1.0]);
        assert_eq!(model.materials[0].beam, Beam { fall_off: 3.0, z_range: 0.0, ..Beam::default() });
        let v = model.meshes[0].vertices[0];
        assert_eq!((v.position, v.color, v.uv), ([1.0, 2.0, 3.0], [30, 20, 10, 40], [0.5, 0.75]));
        assert_eq!(model.meshes[0].draws[0].index_count, 3);
    }

    #[test]
    fn an_index_past_the_vertices_is_refused() {
        assert_eq!(parse_model(&model(1)), Err(Error::Invalid("DME index")));
    }

    #[test]
    fn every_truncation_is_an_error() {
        let file = model(0);
        for length in 0..file.len() {
            assert!(parse_model(&file[..length]).is_err(), "{length}");
        }
    }

    #[test]
    fn draw_calls_split_by_mesh_and_map_bones() {
        let mut tail = Vec::new();
        words(&mut tail, &[2, 1, 0, 1, 0, 1, 0, 1, 0, 3, u32::MAX, 1, 1, 0, 1, 0, 1, 0, 3]);
        words(&mut tail, &[2, 0x0002_0001, 0, 2]); // map: bone 1 in slot 2, bone 0 in slot 0
        for i in 0..2 {
            floats(&mut tail, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, i as f32, 0.0, 0.0]);
        }
        floats(&mut tail, &[0.0; 6]);
        floats(&mut tail, &[-1.0, 0.0, -1.0, 1.0, 2.0, 1.0]);
        words(&mut tail, &[111, 222]);
        // The first draw is bit 0 of this model, which it calls the hands: bit 15 of the masks.
        words(&mut tail, &[2, name_hash("FOS_hands"), name_hash("FOS_feet")]);
        let mesh = Mesh { vertices: vec![Vertex::default()], indices: vec![0; 3], ..Mesh::default() };
        let mut meshes = vec![mesh.clone(), mesh];
        let bones = skinning(&mut Reader::new(&tail, "DME"), &mut meshes).unwrap();
        assert_eq!(bones[1].name, 222);
        assert_eq!((bones[1].inverse_bind[3][0], bones[1].room), (1.0, [[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]]));
        assert_eq!((meshes[0].draws[0].zones, &meshes[0].draws[0].bones[..]), (1 << 15, &[0, 0, 1][..]));
        assert_eq!((meshes[1].draws[0].zones, &meshes[1].draws[0].bones[..]), (0, &[0][..]));
    }

    #[test]
    fn skeletons_need_parents_first() {
        let file = |parent: u16| {
            let mut out = b"DSKE".to_vec();
            words(&mut out, &[2, 4]);
            out.extend(b"A\0B\0");
            words(&mut out, &[2, 0, 0xffff_ffff, 2, u32::from(parent)]);
            floats(&mut out, &[0.5; 24]);
            out
        };
        let joints = parse_skeleton(&file(0)).unwrap();
        assert_eq!((joints[1].name.as_str(), joints[1].parent), ("B", Some(0)));
        assert!(parse_skeleton(&file(1)).is_err());
        assert!(parse_skeleton(&file(0)[..60]).is_err());
    }

    #[test]
    fn one_long_name_used_often_is_an_error() {
        let name = "A".repeat(500_000);
        let mut dma = b"DMAT".to_vec();
        words(&mut dma, &[1, name.len() as u32 + 1]);
        dma.extend(name.as_bytes());
        dma.push(0);
        let mut dsk = b"DSKE".to_vec();
        words(&mut dsk, &[2, name.len() as u32 + 1]);
        dsk.extend(name.as_bytes());
        dsk.push(0);
        let (count, hash) = (20_000, name_hash(&name));
        words(&mut dma, &[1, 7, 8 + count * 20, 0, count]);
        words(&mut dsk, &[count]);
        for _ in 0..count {
            words(&mut dma, &[1, 4, 5, 4, hash]);
            words(&mut dsk, &[0, u32::MAX]);
        }
        dsk.resize(dsk.len() + count as usize * 48, 0);
        assert_eq!(parse_materials(&dma).err(), Some(Error::Limit("DMAT name")));
        assert_eq!(parse_skeleton(&dsk).err(), Some(Error::Limit("DSK name")));
    }
}
