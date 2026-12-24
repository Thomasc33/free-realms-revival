//! Reads the part of glTF 2.0 a model needs: triangles, joints, and clips with straight lines
//! between their keys. Both sides measure in metres with Y up, +Z ahead and +X left, so numbers stay
//! as they are; only the front of a triangle turns round.
use crate::{
    Error, Result, clip, fail, file_name, limits,
    mesh::{Draw, Vertex},
    skeleton::{Joint, Place, world},
};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Doc {
    buffers: Vec<Buffer>,
    buffer_views: Vec<View>,
    accessors: Vec<Accessor>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    materials: Vec<Named>,
    skins: Vec<Skin>,
    animations: Vec<Animation>,
}

#[derive(Deserialize)]
struct Buffer {
    uri: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Node {
    name: String,
    children: Vec<usize>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
    matrix: Option<Vec<f32>>,
    mesh: Option<usize>,
    skin: Option<usize>,
}

#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Primitive>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: BTreeMap<String, usize>,
    indices: Option<usize>,
    material: usize,
    #[serde(default = "triangles")]
    mode: u32,
}

fn triangles() -> u32 {
    4
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Skin {
    joints: Vec<usize>,
}

#[derive(Deserialize)]
struct Animation {
    name: String,
    channels: Vec<Channel>,
    samplers: Vec<Sampler>,
}

#[derive(Deserialize)]
struct Channel {
    sampler: usize,
    target: Target,
}

#[derive(Deserialize)]
struct Target {
    node: usize,
    path: String,
}

#[derive(Deserialize)]
struct Sampler {
    input: usize,
    output: usize,
    #[serde(default)]
    interpolation: Option<String>,
}

/// Triangles of one material, with joints counted over the whole model.
pub struct Shape {
    pub material: String,
    pub draws: Vec<Draw>,
}

pub struct Model {
    pub shapes: Vec<Shape>,
    /// Empty when nothing bends. Parents come first.
    pub joints: Vec<Joint>,
    pub clips: BTreeMap<String, clip::Clip>,
}

fn at<'a, T>(list: &'a [T], index: usize, what: &str) -> Result<&'a T> {
    list.get(index).ok_or_else(|| Error(format!("the glTF names a {what} that is not there")))
}

fn base64(text: &str) -> Result<Vec<u8>> {
    let (mut bits, mut count, mut out) = (0u32, 0, Vec::with_capacity(text.len() / 4 * 3));
    for c in text.bytes().filter(|&c| c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return fail("the glTF's data is damaged"),
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Ok(out)
}

struct Source {
    doc: Doc,
    buffers: Vec<Vec<u8>>,
}

impl Source {
    fn open(path: &Path) -> Result<Self> {
        let io = |p: &Path, e: std::io::Error| Error(format!("{}: {e}", p.display()));
        let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
        let doc: Doc = serde_json::from_slice(&bytes).map_err(|e| Error(format!("{}: {e}", path.display())))?;
        let mut buffers = Vec::new();
        for Buffer { uri } in &doc.buffers {
            buffers.push(match uri.split_once(";base64,") {
                Some((_, data)) => base64(data)?,
                None => {
                    file_name(uri, &["bin"])?; // Never a file from elsewhere on the author's computer.
                    let beside = path.with_file_name(uri);
                    std::fs::read(&beside).map_err(|e| io(&beside, e))?
                }
            });
        }
        Ok(Self { doc, buffers })
    }

    /// An accessor's numbers, `N` to a row. Whole numbers come out as they are, or as parts of 1.
    fn rows<const N: usize>(&self, accessor: usize) -> Result<Vec<[f32; N]>> {
        let a = at(&self.doc.accessors, accessor, "list")?;
        let v = at(&self.doc.buffer_views, a.buffer_view, "part of its data")?;
        let (size, most) = match a.component_type {
            5121 => (1, 255.0),
            5123 => (2, 65535.0),
            5125 => (4, 1.0),
            5126 => (4, 1.0),
            other => return fail(format!("numbers of the kind {other} are not read")),
        };
        let data = at(&self.buffers, v.buffer, "data")?.get(v.byte_offset..).unwrap_or_default();
        let data = &data[..data.len().min(v.byte_length)];
        let stride = v.byte_stride.unwrap_or(size * N);
        (0..a.count)
            .map(|i| {
                let mut row = [0.0; N];
                for (j, out) in row.iter_mut().enumerate() {
                    let from = a.byte_offset + i * stride + j * size;
                    let Some(b) = data.get(from..from + size) else { return fail("the glTF's data is too short") };
                    let value = match (a.component_type, b) {
                        (5126, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
                        (_, &[a]) => a.into(),
                        (_, &[a, b]) => u16::from_le_bytes([a, b]).into(),
                        (_, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]) as f32,
                        _ => 0.0,
                    };
                    *out = if a.normalized { value / most } else { value };
                }
                Ok(row)
            })
            .collect()
    }

    /// The joints with the root first, and where each of the skin's own places went.
    fn joints(&self, skin: &Skin) -> Result<(Vec<Joint>, Vec<usize>, Vec<([f32; 3], [f32; 4])>)> {
        let parent = |node: usize| self.doc.nodes.iter().position(|n| n.children.contains(&node));
        let mut order: Vec<usize> = Vec::new();
        while order.len() < skin.joints.len() {
            let ready = |n: &&usize| {
                !order.contains(n) && parent(**n).is_none_or(|p| order.contains(&p) || !skin.joints.contains(&p))
            };
            let Some(&next) = skin.joints.iter().find(ready) else { return fail("the glTF's joints go in a circle") };
            order.push(next);
        }
        let mut joints = Vec::new();
        let mut rest = Vec::new();
        for &node in &order {
            let n = at(&self.doc.nodes, node, "joint")?;
            if n.matrix.is_some() || n.scale.is_some_and(|s| s.iter().any(|v| (v - 1.0).abs() > 1e-5)) {
                return fail(format!("the joint {} is scaled or has a matrix; joints only move and turn", n.name));
            }
            let (place, turn) = (n.translation.unwrap_or_default(), n.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]));
            let parent = parent(node).and_then(|p| order.iter().position(|&o| o == p));
            joints.push(Joint { name: n.name.clone(), parent, local: clip::place(place, turn) });
            rest.push((place, turn));
        }
        let went = skin.joints.iter().map(|n| order.iter().position(|o| o == n).unwrap_or_default()).collect();
        Ok((joints, went, rest))
    }

    fn shape(&self, p: &Primitive, went: &[usize]) -> Result<Shape> {
        if p.mode != 4 {
            return fail("only triangles are read");
        }
        let need = |name: &str| {
            p.attributes.get(name).copied().ok_or_else(|| Error(format!("the glTF's triangles have no {name}")))
        };
        let positions = self.rows::<3>(need("POSITION")?)?;
        let normals = self.rows::<3>(need("NORMAL")?)?;
        let uvs = self.rows::<2>(need("TEXCOORD_0")?)?;
        let colors = p.attributes.get("COLOR_0").map(|&a| self.rows::<4>(a)).transpose()?;
        let bend = if went.is_empty() {
            None
        } else {
            Some((self.rows::<4>(need("JOINTS_0")?)?, self.rows::<4>(need("WEIGHTS_0")?)?))
        };
        let corners: Vec<usize> = match p.indices {
            Some(a) => self.rows::<1>(a)?.into_iter().map(|[i]| i as usize).collect(),
            None => (0..positions.len()).collect(),
        };
        if corners.len() > limits::TRIANGLES * 3 {
            return fail("too many triangles");
        }

        // Which joints a point really hangs on.
        let hold = |i: usize| -> Result<Vec<(u16, f32)>> {
            let Some((joints, weights)) = &bend else { return Ok(Vec::new()) };
            let (joints, weights) = (at(joints, i, "point")?, at(weights, i, "point")?);
            let mut out: Vec<(u16, f32)> = Vec::new();
            for (&joint, &weight) in joints.iter().zip(weights).filter(|(_, w)| **w > 0.0) {
                out.push((*at(went, joint as usize, "joint")? as u16, weight));
            }
            let sum: f32 = out.iter().map(|w| w.1).sum();
            out.iter_mut().for_each(|w| w.1 /= sum);
            out.sort_by(|a, b| b.1.total_cmp(&a.1));
            if out.is_empty() { fail("a point hangs on no joint") } else { Ok(out) }
        };

        let mut draws: Vec<Draw> = Vec::new();
        let mut placed: Vec<BTreeMap<usize, u16>> = Vec::new();
        for triangle in corners.chunks_exact(3) {
            let holds = [hold(triangle[0])?, hold(triangle[1])?, hold(triangle[2])?];
            let mut wanted: Vec<u16> = holds.iter().flatten().map(|h| h.0).collect();
            wanted.sort();
            wanted.dedup();
            // The first group that has room for the joints this triangle needs.
            let fits = |d: &Draw| {
                d.bones.len() + wanted.iter().filter(|b| !d.bones.contains(b)).count() <= limits::PALETTE
            };
            let group = draws.iter().position(fits).unwrap_or(draws.len());
            if group == draws.len() {
                draws.push(Draw::default());
                placed.push(BTreeMap::new());
            }
            let (draw, placed) = (&mut draws[group], &mut placed[group]);
            for bone in wanted {
                if !draw.bones.contains(&bone) {
                    draw.bones.push(bone);
                }
            }
            // Clockwise is the front there, the other way round here.
            for corner in [0, 2, 1] {
                let i = triangle[corner];
                if let Some(&at) = placed.get(&i) {
                    draw.indices.push(at);
                    continue;
                }
                let (mut weights, mut bones) = ([1.0, 0.0, 0.0], [0u8; 4]);
                for (slot, &(bone, weight)) in holds[corner].iter().take(4).enumerate() {
                    bones[slot] = draw.bones.iter().position(|&b| b == bone).unwrap_or_default() as u8;
                    if slot < 3 {
                        weights[slot] = weight;
                    }
                }
                let color = match &colors {
                    Some(c) => at(c, i, "point")?.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8),
                    None => [128, 128, 128, 255],
                };
                placed.insert(i, draw.vertices.len() as u16);
                draw.indices.push(draw.vertices.len() as u16);
                draw.vertices.push(Vertex {
                    position: *at(&positions, i, "point")?,
                    normal: *at(&normals, i, "point")?,
                    uv: *at(&uvs, i, "point")?,
                    color: [color[2], color[1], color[0], color[3]],
                    weights,
                    bones,
                });
                if draw.vertices.len() > limits::VERTICES {
                    return fail("too many points");
                }
            }
        }
        Ok(Shape { material: at(&self.doc.materials, p.material, "material")?.name.clone(), draws })
    }

    fn clip(&self, a: &Animation, order: &[usize], joints: &[Joint], rest: &[([f32; 3], [f32; 4])]) -> Result<clip::Clip> {
        let mut out = clip::Clip { seconds: 0.0, bones: Vec::new() };
        for (joint, &(place, turn)) in joints.iter().zip(rest) {
            let track = clip::Track { place: clip::Keys(vec![(0.0, place)]), turn: clip::Keys(vec![(0.0, turn)]) };
            out.bones.push(clip::Bone { name: joint.name.clone(), parent: joint.parent, place, turn, track });
        }
        for channel in &a.channels {
            let sampler = at(&a.samplers, channel.sampler, "curve")?;
            if sampler.interpolation.as_deref().is_some_and(|i| i != "LINEAR") {
                return fail(format!("the clip {} is not LINEAR", a.name));
            }
            let times = self.rows::<1>(sampler.input)?;
            out.seconds = times.iter().fold(out.seconds, |most, [t]| most.max(*t));
            let Some(bone) = order.iter().position(|&n| n == channel.target.node) else {
                return fail(format!("the clip {} moves something that is not a joint", a.name));
            };
            let track = &mut out.bones[bone].track;
            match channel.target.path.as_str() {
                "translation" => track.place = keys(&times, self.rows(sampler.output)?),
                "rotation" => {
                    let mut values = self.rows::<4>(sampler.output)?;
                    // The same turn has two spellings; take the one next to the last.
                    for i in 1..values.len() {
                        if (0..4).map(|k| values[i][k] * values[i - 1][k]).sum::<f32>() < 0.0 {
                            values[i] = values[i].map(|v| -v);
                        }
                    }
                    track.turn = keys(&times, values);
                }
                other => return fail(format!("the clip {} changes the {other} of a joint", a.name)),
            }
        }
        Ok(out)
    }
}

fn keys<const N: usize>(times: &[[f32; 1]], values: Vec<[f32; N]>) -> clip::Keys<N> {
    clip::Keys(times.iter().map(|t| t[0]).zip(values).collect())
}

pub fn read(path: &Path) -> Result<Model> {
    let source = Source::open(path)?;
    let doc = &source.doc;
    let skin = match &doc.skins[..] {
        [] => None,
        [skin] => Some(skin),
        _ => return fail("a model has one skin at most"),
    };
    let (joints, went, rest) = skin.map(|s| source.joints(s)).transpose()?.unwrap_or_default();
    let mut shapes: Vec<Shape> = Vec::new();
    for node in doc.nodes.iter().filter(|n| n.mesh.is_some()) {
        if node.skin.is_some() == joints.is_empty() {
            return fail("either every mesh of a model has the skin, or none");
        }
        if node.skin.is_none() && (node.translation.is_some() || node.rotation.is_some() || node.matrix.is_some() || node.scale.is_some()) {
            return fail(format!("{} is moved by its node; put the move into its points", node.name));
        }
        for primitive in &at(&doc.meshes, node.mesh.unwrap_or_default(), "mesh")?.primitives {
            shapes.push(source.shape(primitive, &went)?);
        }
    }
    let mut order = vec![0; joints.len()];
    for (own, &to) in skin.iter().flat_map(|s| &s.joints).zip(&went) {
        order[to] = *own;
    }
    let mut clips = BTreeMap::new();
    for animation in &doc.animations {
        clips.insert(animation.name.clone(), source.clip(animation, &order, &joints, &rest)?);
    }
    Ok(Model { shapes, joints, clips })
}

/// Hang a model that was made in its own place on a joint of another skeleton.
pub fn at_rest(joints: &[Joint], name: &str) -> Option<Place> {
    joints.iter().position(|j| j.name.eq_ignore_ascii_case(name)).map(|i| world(joints)[i])
}
