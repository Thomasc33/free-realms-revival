//! What a car can touch: the terrain and the objects' collision meshes as triangles in a grid,
//! sorted by what the mesh is made of. The original decides that at 00778774 to 007787bc when it
//! builds a mesh's body, and maps the material to a kind of ground at 0076be20.
use fr_assets::{Packs, adr, cdt, terrain};
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::collections::{BTreeMap, HashMap, HashSet};

const CELL_M: f32 = 6.0;
/// Triangles over more cells than this are kept in one list that is looked at everywhere.
const MOST_CELLS: i64 = 64;
/// (R) The terrain's own ground; its chunks name no material. As the dirt and asphalt meshes do.
const TERRAIN: u16 = 101;

/// Ground that holds the car: gravity pulls towards it instead of down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    None,
    /// While the car drives forward: loops and banks (material 6).
    Moving,
    /// Always: the walls to ride on (material 24).
    Always,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Surface {
    /// The key of `Spec::grips`; 0 has no grip.
    pub grip: u16,
    pub hold: Hold,
}

enum Matter {
    Solid(Surface),
    Gate,
    Nothing,
}

fn matter(material: u16) -> Matter {
    let grip = match material {
        2 | 6 | 11 => 101,
        12 | 25 => 211,
        13 => 212,
        14 => 213,
        15 => 214,
        16..=18 => 311 + material - 16,
        19..=22 => 411 + material - 19,
        26 => 102,
        27..=29 => 511 + material - 27,
        30..=32 => 105 + material - 30,
        33..=35 => 514 + material - 33,
        39..=41 => 611 + material - 39,
        43 => 614,
        _ => 0,
    };
    let hold = match material {
        6 => Hold::Moving,
        24 => Hold::Always,
        _ => Hold::None,
    };
    match material {
        2 | 6 | 7 | 9..=22 | 24..=43 => Matter::Solid(Surface { grip, hold }),
        5 => Matter::Gate,
        // 1 and 3 are the cars' own bodies, 4 and 8 other triggers; ordinary scenery is 0. The curtains
        // called fail-safe triggers (23) only set a mark that nothing in the original reads
        // (00feb936).
        _ => Matter::Nothing,
    }
}

type Triangle = [Vec3; 3];

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub point: Vec3,
    /// Towards the side the car is on.
    pub normal: Vec3,
    /// Along the ray, or from the asked point.
    pub distance: f32,
    pub surface: Surface,
}

/// Triangles with a tag each.
#[derive(Default)]
struct Mesh {
    triangles: Vec<(Triangle, Surface)>,
    cells: HashMap<(i32, i32), Vec<u32>>,
    wide: Vec<u32>,
}

fn cell(v: f32) -> i32 {
    (v / CELL_M).floor() as i32
}

impl Mesh {
    /// `false` for a damaged triangle, which is left out.
    fn add(&mut self, t: Triangle, surface: Surface) -> bool {
        let (min, max) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        // A damaged mesh must not fill the whole grid.
        if t.iter().any(|p| !p.is_finite()) || max.abs().max(min.abs()).max_element() > 1e5 || (max - min).length() > 4000.0 {
            return false;
        }
        let index = self.triangles.len() as u32;
        self.triangles.push((t, surface));
        let across = |a, b| i64::from(cell(b) - cell(a)) + 1;
        if across(min.x, max.x) * across(min.z, max.z) > MOST_CELLS {
            self.wide.push(index);
            return true;
        }
        for x in cell(min.x)..=cell(max.x) {
            for z in cell(min.z)..=cell(max.z) {
                self.cells.entry((x, z)).or_default().push(index);
            }
        }
        true
    }

    /// Triangles in the cells of a box, some of them more than once.
    fn within(&self, min: Vec3, max: Vec3) -> impl Iterator<Item = &(Triangle, Surface)> {
        // Asked for a sensible box only: a car that has gone astray must not cost minutes.
        let last = |a: f32, b: f32| cell(b).min(cell(a).saturating_add(64));
        let cells = (cell(min.x)..=last(min.x, max.x))
            .flat_map(move |x| (cell(min.z)..=last(min.z, max.z)).map(move |z| (x, z)));
        let listed = cells.filter_map(|c| self.cells.get(&c)).flatten();
        listed.chain(&self.wide).map(|&i| &self.triangles[i as usize])
    }
}

fn normal(t: &Triangle) -> Vec3 {
    (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
}

/// How far along `ray` the triangle is hit, from either side.
fn hit(t: &Triangle, from: Vec3, ray: Vec3) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = ray.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = from - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = ray.dot(q) / det;
    // A little over the edge, or a ray can slip between two triangles that share it.
    let edge = -1e-4;
    (u >= edge && v >= edge && u + v <= 1.0 - edge).then(|| e2.dot(q) / det).filter(|&d| d >= 0.0)
}

fn closest(t: &Triangle, p: Vec3) -> Vec3 {
    let n = normal(t);
    if n != Vec3::ZERO && (0..3).all(|i| (t[(i + 1) % 3] - t[i]).cross(p - t[i]).dot(n) >= 0.0) {
        return p - n * (p - t[0]).dot(n);
    }
    let on_edge = |i: usize| {
        let (a, d) = (t[i], t[(i + 1) % 3] - t[i]);
        a + d * ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0)
    };
    let near = |a: Vec3, b: Vec3| if b.distance_squared(p) < a.distance_squared(p) { b } else { a };
    near(near(on_edge(0), on_edge(1)), on_edge(2))
}

/// One arena or track.
#[derive(Default)]
pub struct World {
    solid: Mesh,
    /// Each checkpoint of a kart track: one connected piece of the gate meshes.
    gates: Vec<Vec<Triangle>>,
    lowest: f32,
}

/// Everything of `zone` that could not be read, for the log; the rest of it still works.
pub type Failures = Vec<(String, fr_assets::Error)>;

impl World {
    /// Read a zone's collision from the player's own packs. The placement of objects is the one
    /// `app/src/library.rs` draws them with.
    pub fn load(packs: &Packs, zone: &str) -> (Self, Failures) {
        let mut world = Self { lowest: f32::MAX, ..Self::default() };
        let mut failures = Vec::new();
        let mut placed = HashSet::new();
        let mut gates = Vec::new();
        let mut meshes = HashMap::new();
        let mut chunks: Vec<&str> = packs
            .names()
            .filter(|name| {
                let rest = name.strip_prefix(zone).and_then(|rest| rest.strip_suffix(".gcnk"));
                rest.is_some_and(|r| r.starts_with('_') && r[1..].split('_').all(|n| n.parse::<i32>().is_ok()))
            })
            .collect();
        chunks.sort_unstable();
        for name in chunks {
            let chunk = match packs.read(name).and_then(|bytes| terrain::parse_chunk(&bytes)) {
                Ok(chunk) => chunk,
                Err(error) => {
                    failures.push((name.to_owned(), error));
                    continue;
                }
            };
            let ground = Surface { grip: TERRAIN, hold: Hold::None };
            for t in chunk.indices.chunks_exact(3) {
                let corner = |i: usize| chunk.vertices.get(t[i] as usize).map(|v| Vec3::from(v.position));
                if let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) {
                    world.add([a, b, c], ground);
                }
            }
            for object in &chunk.objects {
                // An object near a border is listed by every chunk it reaches.
                let place = [object.position, object.rotation].map(|v| v.map(f32::to_bits));
                if !placed.insert((object.id, object.actor.clone(), place)) {
                    continue;
                }
                for (material, mesh) in models(packs, &object.actor, &mut meshes, &mut failures) {
                    let [yaw, pitch, roll] = object.rotation;
                    let transform = Mat4::from_scale_rotation_translation(
                        Vec3::splat(object.scale),
                        Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll),
                        object.position.into(),
                    );
                    let triangles = mesh.iter().map(|t| t.map(|p| transform.transform_point3(p)));
                    match matter(*material) {
                        Matter::Solid(surface) => triangles.for_each(|t| world.add(t, surface)),
                        Matter::Gate => gates.extend(triangles),
                        Matter::Nothing => {}
                    }
                }
            }
        }
        world.gates = pieces(gates);
        (world, failures)
    }

    pub fn add(&mut self, triangle: Triangle, surface: Surface) {
        if self.solid.add(triangle, surface) {
            self.lowest = self.lowest.min(triangle[0].y.min(triangle[1].y).min(triangle[2].y));
        }
    }

    #[cfg(test)]
    pub(crate) fn add_gate(&mut self, triangle: Triangle) {
        self.gates.push(vec![triangle]);
    }

    pub fn triangles(&self) -> usize {
        self.solid.triangles.len()
    }

    pub fn gates(&self) -> usize {
        self.gates.len()
    }

    /// The first thing on the way from `from` along `ray` (of length 1).
    pub fn ray(&self, from: Vec3, ray: Vec3, reach: f32) -> Option<Contact> {
        let to = from + ray * reach;
        let mut nearest: Option<(f32, &(Triangle, Surface))> = None;
        for t in self.solid.within(from.min(to), from.max(to)) {
            if let Some(d) = hit(&t.0, from, ray).filter(|&d| d <= nearest.map_or(reach, |n| n.0)) {
                nearest = Some((d, t));
            }
        }
        nearest.map(|(distance, (t, surface))| {
            let n = normal(t);
            let normal = if n.dot(ray) > 0.0 { -n } else { n };
            Contact { point: from + ray * distance, normal, distance, surface: *surface }
        })
    }

    /// Everything closer to `center` than `radius`.
    pub fn touching(&self, center: Vec3, radius: f32, found: &mut Vec<Contact>) {
        let r = Vec3::splat(radius);
        for (t, surface) in self.solid.within(center - r, center + r) {
            let point = closest(t, center);
            let away = center - point;
            let distance = away.length();
            if distance < radius && distance > 1e-6 {
                found.push(Contact { point, normal: away / distance, distance, surface: *surface });
            }
        }
    }

    /// The checkpoint a car passed through on this way.
    pub fn gate_between(&self, from: Vec3, to: Vec3) -> Option<usize> {
        let way = to - from;
        let crossed = |t: &Triangle| hit(t, from, way).is_some_and(|d| d <= 1.0);
        self.gates.iter().position(|gate| gate.iter().any(crossed))
    }

    /// (R) Whether a place is far under all of the course: a car there has fallen off. A course of which
    /// nothing could be read has no under.
    pub fn is_under(&self, place: Vec3) -> bool {
        self.triangles() > 0 && place.y < self.lowest - 30.0
    }
}

type Model = (u16, Vec<Triangle>);

/// The collision meshes of a placed object: one actor, or a set of them.
fn models<'a>(
    packs: &Packs,
    actor: &str,
    known: &'a mut HashMap<String, Vec<Model>>,
    failures: &mut Failures,
) -> &'a [Model] {
    known.entry(actor.to_owned()).or_insert_with(|| {
        let mut meshes = Vec::new();
        let mut read = |name: &str| packs.read(name).map_err(|error| failures.push((name.to_owned(), error))).ok();
        let members = if actor.ends_with(".agr") {
            let set = read(actor).map(|bytes| adr::parse_actor_set(&String::from_utf8_lossy(&bytes)));
            set.into_iter().flatten().map(|member| member.actor).collect()
        } else {
            vec![actor.to_owned()]
        };
        for member in members {
            let Some(Ok(actor)) = read(&member).map(|bytes| adr::parse_actor(&bytes)) else { continue };
            let Some(bytes) = actor.collision.and_then(|name| read(&name)) else { continue };
            let Ok(mesh) = cdt::parse_collision(&bytes) else { continue };
            let corner = |i: u16| Vec3::from(mesh.vertices[usize::from(i)]);
            meshes.push((mesh.material, mesh.triangles.iter().map(|t| t.map(corner)).collect()));
        }
        meshes
    })
}

/// Triangles that share a corner belong together. The server's gates were made the same way
/// (`gate_curtains` of its `kart_tracks`), but a gate's number is the server's alone.
fn pieces(triangles: Vec<Triangle>) -> Vec<Vec<Triangle>> {
    fn root(of: &mut [usize], mut i: usize) -> usize {
        while of[i] != i {
            of[i] = of[of[i]];
            i = of[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..triangles.len()).collect();
    let mut corners = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        for p in t {
            // To the centimetre: neighbours round differently after the transform.
            let key = (p * 100.0).round().as_ivec3();
            let other = *corners.entry(key).or_insert(i);
            let (a, b) = (root(&mut parent, i), root(&mut parent, other));
            parent[a] = b;
        }
    }
    let mut found = BTreeMap::<usize, Vec<Triangle>>::new();
    for (i, t) in triangles.into_iter().enumerate() {
        found.entry(root(&mut parent, i)).or_default().push(t);
    }
    found.into_values().collect()
}
