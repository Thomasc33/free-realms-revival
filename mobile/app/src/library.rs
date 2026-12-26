//! Turns the client's files into things on the graphics card, sharing what is used twice.
use crate::{
    actor::Rig,
    effects::Standing,
    gpu::Gpu,
    ground::Ground,
    icons::Picture,
    scene::{self, Geometry, Layouts, Mesh, ModelVertex, Part, Sphere, Terrain, TerrainVertex, Tile},
};
use fr_assets::{
    Error, Image, Packs, Result, adr, cdt, dds,
    dme::{self, Beam, TintBy, param},
    terrain,
};
use fr_sound::ActorSounds;
use glam::{EulerRot, Mat4, Vec2, Vec3};
use std::{
    collections::{BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

/// Which chunk of a zone: x and z in chunks of 256 m.
pub type ChunkAt = (i32, i32);

pub fn chunk_at(position: Vec3) -> ChunkAt {
    let at = |v: f32| (v / terrain::CHUNK_M).floor() as i32;
    (at(position.x), at(position.z))
}

/// One loaded chunk.
pub struct Region {
    pub terrain: Terrain,
    pub lamps: Vec<terrain::Lamp>,
    pub instances: Vec<scene::Instance>,
    pub ground: Ground,
    pub effects: Vec<Standing>,
    /// What always sounds, such as fires and falling water, each with a key of its own.
    pub sounds: Vec<(u64, Vec3, Arc<ActorSounds>)>,
    /// The number of the sky over each tile, see [`terrain::Tile::region`].
    pub skies: HashMap<[i32; 2], u32>,
}

/// An actor file and what it wears: texture and tint aliases, or a colour of its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    pub actor: String,
    pub textures: Vec<String>,
    pub tint: String,
    /// Takes the place of the tint.
    pub color: Option<[f32; 3]>,
}

impl From<adr::Member> for Look {
    fn from(member: adr::Member) -> Self {
        Self { actor: member.actor, textures: member.textures, tint: member.tint.unwrap_or_default(), color: None }
    }
}

type Cache<K, V> = Mutex<HashMap<K, Weak<V>>>;

pub struct Library {
    pub packs: Packs,
    pub gpu: Arc<Gpu>,
    layouts: Arc<Layouts>,
    textures: Cache<String, wgpu::TextureView>,
    geometry: Cache<String, Geometry>,
    /// By actor and everything it wears, see [`Library::dressed`].
    models: Cache<String, scene::Model>,
    rigs: Cache<String, Rig>,
    sounds: Cache<String, ActorSounds>,
    white: Arc<wgpu::TextureView>,
    /// White ground. Its alpha is how much it shines: not at all.
    dull: Arc<wgpu::TextureView>,
    /// Every file read so far, to make a small pack from (`--export`).
    used: Mutex<BTreeSet<String>>,
    failures: Mutex<BTreeSet<String>>,
}

/// An error without the name of the file, when that name came from a server.
pub fn nameless(error: &Error) -> Error {
    match error {
        Error::Missing(_) => Error::Missing("a file".into()),
        Error::Io(_) => Error::Io("a file cannot be read".into()),
        error => error.clone(),
    }
}

/// (R) A damaged copy or a hostile server can fail in endless ways; the log has the first ones.
const MOST_FAILURES: usize = 1000;

/// Whether to say this failure: the first time, and while there are not too many.
fn first_time(failures: &mut BTreeSet<String>, what: &str) -> bool {
    failures.len() < MOST_FAILURES && failures.insert(what.to_lowercase())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The cached value, or a new one. Two threads may make the same value at once; that costs a
/// little time and nothing else.
fn cached<K: std::hash::Hash + Eq + Clone, V, E>(
    cache: &Cache<K, V>,
    key: &K,
    make: impl FnOnce() -> Result<V, E>,
) -> Result<Arc<V>, E> {
    if let Some(value) = lock(cache).get(key).and_then(Weak::upgrade) {
        return Ok(value);
    }
    let value = Arc::new(make()?);
    lock(cache).insert(key.clone(), Arc::downgrade(&value));
    Ok(value)
}

/// Do the work of a loading thread. A panic in it is an error like any other: the thread goes on, and
/// whoever waits for the answer gets one.
pub fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(Error::Invalid("data: reading it stopped with a panic")))
}

impl Library {
    pub fn new(packs: Packs, gpu: Arc<Gpu>, layouts: Arc<Layouts>) -> Self {
        let white = |alpha| {
            let texel = vec![255, 255, 255, alpha];
            let image = Image { format: fr_assets::Format::Rgba8, width: 1, height: 1, mips: vec![texel] };
            Arc::new(gpu.texture(&image).expect("every device takes one texel"))
        };
        Self {
            packs,
            white: white(255),
            dull: white(0),
            gpu,
            layouts,
            textures: Cache::default(),
            geometry: Cache::default(),
            models: Cache::default(),
            rigs: Cache::default(),
            sounds: Cache::default(),
            used: Mutex::default(),
            failures: Mutex::default(),
        }
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let bytes = self.packs.read(name)?;
        lock(&self.used).insert(name.to_lowercase());
        Ok(bytes)
    }

    /// A file the client keeps loose; a pack made by `--export` has it inside.
    pub fn read_loose(&self, path: &str) -> Result<Vec<u8>> {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.packs.read_loose(path).or_else(|_| self.packs.read(name))
    }

    pub fn used(&self) -> Vec<String> {
        lock(&self.used).iter().cloned().collect()
    }

    /// Say once that something could not be shown.
    pub fn failed(&self, what: &str, error: &fr_assets::Error) {
        if first_time(&mut lock(&self.failures), what) {
            log::warn!("{what}: {error}");
        }
    }

    pub fn image(&self, name: &str) -> Result<Image> {
        let bytes = self.read(name)?;
        if name.to_lowercase().ends_with(".tga") { dds::parse_tga(&bytes) } else { dds::parse_dds(&bytes) }
    }

    /// A texture that one can do without.
    pub fn found(&self, name: &str) -> Result<Arc<wgpu::TextureView>> {
        cached(&self.textures, &name.to_lowercase(), || self.gpu.texture(&self.image(name)?))
    }

    /// A texture, or plain white when it cannot be read.
    pub fn texture(&self, name: &str) -> Arc<wgpu::TextureView> {
        self.texture_or(name, &self.white)
    }

    fn texture_or(&self, name: &str, other: &Arc<wgpu::TextureView>) -> Arc<wgpu::TextureView> {
        self.found(name).unwrap_or_else(|error| {
            self.failed(name, &error);
            other.clone()
        })
    }

    /// A texture for the interface.
    pub fn picture(&self, view: &wgpu::TextureView, aspect: f32) -> Picture {
        Picture { group: self.layouts.picture(&self.gpu, view), aspect }
    }

    pub fn actor(&self, name: &str) -> Result<adr::Actor> {
        adr::parse_actor(&self.read(name)?)
    }

    fn geometry(&self, name: &str) -> Result<Arc<Geometry>> {
        cached(&self.geometry, &name.to_lowercase(), || {
            let mut model = dme::parse_model(&self.read(name)?)?;
            let meshes = model.meshes.iter().map(|mesh| self.upload(mesh)).collect();
            for mesh in &mut model.meshes {
                (mesh.vertices, mesh.indices) = Default::default();
            }
            Ok(Geometry { model, meshes })
        })
    }

    /// The meshes of a model with light beams for one place, if a beam meets the land there: the second
    /// texture place of its corners, which it does not use, says how high over the land they are.
    fn over_land(&self, name: &str, parts: &[Part], place: &Mat4, ground: &Ground) -> Result<Option<Arc<Geometry>>> {
        /// (R) What stands so far below the land is in a cave, whose floor is no land.
        const UNDER: f32 = 3.0;
        let origin = place.w_axis.truncate();
        let Some(middle) = ground.land_at(origin).filter(|land| land - origin.y < UNDER) else { return Ok(None) };
        let mut model = dme::parse_model(&self.read(name)?)?;
        let mut meets = false;
        for part in parts.iter().filter(|part| part.z_range > 0.0) {
            for corner in &mut model.meshes[part.mesh].vertices {
                let at = place.transform_point3(corner.position.into());
                // A wide one may reach into the next chunk.
                let height = at.y - ground.land_at(at).unwrap_or(middle);
                corner.uv2 = [height, 0.0];
                meets |= height < part.z_range;
            }
        }
        if !meets {
            return Ok(None);
        }
        let meshes = model.meshes.iter().map(|mesh| self.upload(mesh)).collect();
        for mesh in &mut model.meshes {
            (mesh.vertices, mesh.indices) = Default::default();
        }
        Ok(Some(Arc::new(Geometry { model, meshes })))
    }

    fn upload(&self, mesh: &dme::Mesh) -> Mesh {
        let mut vertices: Vec<ModelVertex> = mesh
            .vertices
            .iter()
            .map(|v| {
                // The file leaves out the fourth weight; the client's shaders make it the rest of 1.
                let [a, b, c] = v.weights.map(|w| w.clamp(0.0, 1.0));
                let weights = [a, b, c, (1.0 - a - b - c).max(0.0)];
                let sum: f32 = weights.iter().sum::<f32>().max(1e-6);
                ModelVertex {
                    position: v.position,
                    normal: scene::snorm(v.normal),
                    uv: [v.uv[0], v.uv[1], v.uv2[0], v.uv2[1]],
                    weights: weights.map(|w| (w / sum * 255.0).round() as u8),
                    bones: [0; 4],
                }
            })
            .collect();
        // Give every vertex the model's bone numbers instead of its draw's own.
        for draw in mesh.draws.iter().filter(|d| !d.bones.is_empty()) {
            let range = draw.first_vertex..draw.first_vertex + draw.vertex_count;
            for (to, from) in vertices[range.clone()].iter_mut().zip(&mesh.vertices[range]) {
                to.bones = from.bones.map(|b| {
                    let bone = draw.bones.get(usize::from(b)).copied().unwrap_or(0);
                    if usize::from(bone) < scene::MAX_BONES { bone as u8 } else { 0 }
                });
            }
        }
        Mesh {
            vertices: self.gpu.buffer(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&vertices)),
            indices: self.gpu.buffer(wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&mesh.indices)),
        }
    }

    /// The pictures of a particle emitter; see `effect_fs` for `kind`.
    pub fn effect_material(
        &self,
        kind: [f32; 3],
        blend: u32,
        color: &wgpu::TextureView,
        mask: Option<&wgpu::TextureView>,
    ) -> wgpu::BindGroup {
        self.layouts.material(&self.gpu, kind, blend, [color, mask.unwrap_or(&self.white)])
    }

    /// What an actor file says about its sounds, shared by all who have it.
    pub fn sounds(&self, actor: &str) -> Arc<ActorSounds> {
        let parse = || ActorSounds::parse(&self.read(actor)?);
        let sounds = cached(&self.sounds, &actor.to_lowercase(), parse);
        sounds.inspect_err(|error| self.failed(actor, error)).unwrap_or_default()
    }

    /// The skeleton of a body and its animation clips, shared by all who have it.
    pub fn rig(&self, name: &str, body: &adr::Actor) -> Result<Arc<Rig>> {
        cached(&self.rigs, &name.to_lowercase(), || Rig::load(self, body))
    }

    /// An actor's model in the given look, without the body zones in `hidden`.
    pub fn dressed(&self, actor: &adr::Actor, look: &Look, hidden: u32) -> Result<Arc<scene::Model>> {
        let textures = look.textures.join("\n");
        let key = format!("{}\n{}\n{textures}\n{:?}\n{hidden:x}", look.actor, look.tint, look.color).to_lowercase();
        cached(&self.models, &key, || self.dress(actor, look, hidden, None))
    }

    /// Named aliases that the actor does not have give way to its default ones, and a picture that is not in the
    /// packs to the next one, down to the model's own: the original drops what fails to load and keeps what the
    /// model already wears (00786ae3, 007849d0).
    /// `over_land`: the meshes for one place, whose light beams know how high they are, see [`Self::over_land`].
    fn dress(&self, actor: &adr::Actor, look: &Look, hidden: u32, over_land: Option<Arc<Geometry>>) -> Result<scene::Model> {
        let missing = || fr_assets::Error::Missing("a model".into());
        let soft = over_land.is_some();
        let geometry = match over_land {
            Some(geometry) => geometry,
            None => self.geometry(actor.model.as_deref().ok_or_else(missing)?)?,
        };
        let model = &geometry.model;
        let separate = actor.materials.as_deref().map(|name| self.read(name).and_then(|b| dme::parse_materials(&b)));
        let materials = match &separate {
            Some(Ok(materials)) => materials,
            _ => &model.materials,
        };
        let mut parts = Vec::new();
        for (index, mesh) in model.meshes.iter().enumerate() {
            let Some(material) = materials.get(mesh.material).or(model.materials.get(mesh.material)) else { continue };
            let texture = |param| {
                let names = || actor.pictures(mesh.material, param, &look.textures).chain(material.texture(param));
                names().find(|name| self.packs.contains(name)).or_else(|| names().next())
            };
            let tints = || actor.tints.iter().filter(|t| usize::from(t.material) == mesh.material);
            let color = tints()
                .find(|t| t.name.eq_ignore_ascii_case(&look.tint))
                .or_else(|| tints().find(|t| t.default))
                .map_or(material.tint, |t| t.color);
            let color = look.color.unwrap_or(color);
            let first = || material.textures.first().map(|(_, name)| name.as_str());
            let diffuse = [param::DIFFUSE, param::WATERFALL, param::LIGHT_BEAM].into_iter().find_map(texture).or_else(first);
            let (mode, second) = match material.tint_by() {
                TintBy::Everywhere => (1, None),
                TintBy::DiffuseAlpha => (2, None),
                TintBy::Mask => (3, texture(param::TINT_MASK)),
                TintBy::Overlay => (4, texture(param::OVERLAY)),
            };
            let load = |name: Option<&str>| name.map_or_else(|| self.white.clone(), |name| self.texture(name));
            let indices = mesh
                .draws
                .iter()
                .filter(|d| d.zones & hidden == 0)
                .map(|d| d.first_index as u32..(d.first_index + d.index_count) as u32)
                .collect();
            let views = [load(diffuse), load(second)];
            let beam = Beam { z_range: if soft { material.beam.z_range } else { 0.0 }, ..material.beam };
            parts.push(Part {
                mesh: index,
                indices,
                kind: material.kind(),
                shades: material.shades(),
                z_range: material.beam.z_range,
                material: self.layouts.shining(&self.gpu, color, mode, beam, views.each_ref().map(|v| &**v)),
                _textures: views.into(),
            });
        }
        let (min, max) = (Vec3::from(model.min), Vec3::from(model.max));
        let bounds = Sphere { center: (min + max) * 0.5, radius: (max - min).length() * 0.5 };
        Ok(scene::Model { parts, bounds, geometry: geometry.clone() })
    }

    /// Load one chunk, or `None` where the zone has none.
    pub fn region(&self, zone: &str, (x, z): ChunkAt, layers: &[terrain::Layer]) -> Result<Option<Region>> {
        let stem = format!("{zone}_{}_{}", z * 4, x * 4);
        let name = format!("{stem}.gcnk");
        if !self.packs.contains(&name) {
            return Ok(None);
        }
        let chunk = terrain::parse_chunk(&self.read(&name)?)?;
        let corner = Vec2::new(x as f32, z as f32) * terrain::CHUNK_M;
        let (mut ground, mut effects) = (Ground::over(corner, corner + terrain::CHUNK_M), Vec::new());
        for triangle in chunk.indices.chunks_exact(3) {
            ground.add([0, 1, 2].map(|i| chunk.vertices[triangle[i] as usize].position.into()));
        }
        ground.is_land();
        let (mut instances, mut sounds) = (Vec::new(), Vec::new());
        for object in &chunk.objects {
            for member in self.members(object) {
                if let Err(error) = self.place(object, &member, &mut instances, &mut ground, &mut effects) {
                    self.failed(&member.actor, &error);
                }
                let heard = self.sounds(&member.actor);
                if !heard.always.is_empty() {
                    // Actors of the server have small numbers; the highest bit keeps these apart.
                    let mut key = DefaultHasher::new();
                    (object.position.map(f32::to_bits), &member.actor).hash(&mut key);
                    sounds.push((key.finish() | 1 << 63, object.position.into(), heard));
                }
            }
        }
        let terrain = self.terrain(&stem, &chunk, layers)?;
        let skies = chunk.tiles.iter().map(|tile| (tile.at, tile.region)).collect();
        Ok(Some(Region { terrain, lamps: chunk.lamps, instances, ground, effects, sounds, skies }))
    }

    /// A placed object is one actor, or a set of them.
    fn members(&self, object: &terrain::Object) -> Vec<adr::Member> {
        if !object.actor.ends_with(".agr") {
            return vec![adr::Member {
                actor: object.actor.clone(),
                tint: Some(object.tint_alias.clone()),
                textures: vec![object.texture_alias.clone()],
            }];
        }
        self.read(&object.actor).map_or_else(
            |error| {
                self.failed(&object.actor, &error);
                Vec::new()
            },
            |bytes| adr::parse_actor_set(&String::from_utf8_lossy(&bytes)),
        )
    }

    fn place(
        &self,
        object: &terrain::Object,
        member: &adr::Member,
        instances: &mut Vec<scene::Instance>,
        ground: &mut Ground,
        effects: &mut Vec<Standing>,
    ) -> Result<()> {
        let actor = self.actor(&member.actor)?;
        let [yaw, pitch, roll] = object.rotation;
        let transform = Mat4::from_scale_rotation_translation(
            Vec3::splat(object.scale),
            glam::Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll),
            object.position.into(),
        );
        if let Some(name) = &actor.collision {
            match self.read(name).and_then(|bytes| cdt::parse_collision(&bytes)) {
                Ok(mesh) => {
                    for t in &mesh.triangles {
                        ground.add(t.map(|i| transform.transform_point3(mesh.vertices[usize::from(i)].into())));
                    }
                }
                Err(error) => self.failed(name, &error),
            }
        }
        let mut key = DefaultHasher::new();
        (transform.to_cols_array().map(f32::to_bits), &member.actor).hash(&mut key);
        let row = |id: &i32| actor.emitters.iter().find(|(one, _)| one == id).map(|(_, row)| row.clone());
        let rows: Vec<_> = actor.standing.iter().filter_map(row).collect();
        if !rows.is_empty() {
            effects.push(Standing { key: key.finish(), place: transform, rows });
        }
        // Sounds, particles and triggers have no model.
        let Some(name) = &actor.model else { return Ok(()) };
        (object.id, &member.tint, &member.textures).hash(&mut key);
        let id = key.finish().max(1);
        // An object that lies over several tiles is in the list of each.
        if instances.iter().any(|other| other.id == id) {
            return Ok(());
        }
        let mut model = self.dressed(&actor, &member.clone().into(), 0)?;
        if model.parts.iter().any(|part| part.z_range > 0.0)
            && let Some(geometry) = self.over_land(name, &model.parts, &transform, ground)?
        {
            model = Arc::new(self.dress(&actor, &member.clone().into(), 0, Some(geometry))?);
        }
        let bounds = Sphere {
            center: transform.transform_point3(model.bounds.center),
            radius: model.bounds.radius * object.scale.abs(),
        };
        instances.push(scene::Instance { model, placement: scene::placement(transform), bounds, id });
        Ok(())
    }

    fn terrain(&self, stem: &str, chunk: &terrain::Chunk, layers: &[terrain::Layer]) -> Result<Terrain> {
        let vertices: Vec<TerrainVertex> = chunk
            .vertices
            .iter()
            .map(|v| TerrainVertex {
                position: v.position,
                normal: scene::snorm(v.normal),
                color: v.color,
                glow: v.glow,
                uv: [v.uv[0], v.uv[1], v.tile_uv[0], v.tile_uv[1]],
            })
            .collect();
        let none = [0; 4].to_vec();
        let mask = if chunk.mask_size > 0 { (chunk.mask_size, chunk.mask.clone()) } else { (1, none) };
        let mask = self.gpu.texture(&Image {
            format: fr_assets::Format::Rgba8,
            width: mask.0,
            height: mask.0,
            mips: vec![mask.1],
        })?;
        // Tiles mostly share their layers, and always their mask.
        let tiles = chunk.tiles.iter().filter(|t| t.index_count > 0).map(|tile| {
            let range = tile.first_index..tile.first_index + tile.index_count;
            let positions = || chunk.indices[range.clone()].iter().map(|&i| Vec3::from(chunk.vertices[i as usize].position));
            let (min, max) = positions().fold((Vec3::MAX, Vec3::MIN), |(a, b), p| (a.min(p), b.max(p)));
            let found: [Option<&terrain::Layer>; 5] = std::array::from_fn(|i| {
                let id = tile.layers.get(i)?;
                let layer = layers.iter().find(|l| l.id == *id);
                if layer.is_none() {
                    self.failed(&format!("{stem} layer {id}"), &fr_assets::Error::Missing("a ground layer".into()));
                }
                layer
            });
            let views = found.map(|l| l.map_or_else(|| self.dull.clone(), |l| self.texture_or(&l.texture, &self.dull)));
            let [a, b, c, d, e] = views.each_ref().map(|v| &**v);
            let layers = self.layouts.terrain(&self.gpu, found.map(|l| l.map_or(1.0, |l| l.repeat)), [&mask, a, b, c, d, e]);
            Tile {
                indices: range.start as u32..range.end as u32,
                bounds: Sphere { center: (min + max) * 0.5, radius: (max - min).length() * 0.5 },
                layers,
                _textures: views.into(),
            }
        });
        Ok(Terrain {
            tiles: tiles.collect(),
            vertices: self.gpu.buffer(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&vertices)),
            indices: self.gpu.buffer(wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&chunk.indices)),
        })
    }

    /// Forget what nothing uses any more.
    pub fn tidy(&self) {
        fn tidy<K: std::hash::Hash + Eq, V>(cache: &Cache<K, V>) {
            let mut cache = lock(cache);
            cache.retain(|_, value| value.strong_count() > 0);
            cache.shrink_to_fit();
        }
        tidy(&self.textures);
        tidy(&self.geometry);
        tidy(&self.models);
        tidy(&self.rigs);
        tidy(&self.sounds);
    }

    pub fn skinned(&self, model: Arc<scene::Model>) -> scene::Skinned {
        self.layouts.skinned(&self.gpu, model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_while_loading_is_an_error_somebody_hears_of() {
        assert_eq!(guarded(|| Ok(1)).ok(), Some(1));
        assert!(guarded(|| -> Result<()> { panic!("a broken file") }).is_err());
    }

    #[test]
    fn failures_are_said_once_and_their_list_ends() {
        let mut failures = BTreeSet::new();
        assert!(first_time(&mut failures, "Tree.dme") && !first_time(&mut failures, "tree.DME"));
        let said = (0..100_000).filter(|i| first_time(&mut failures, &format!("model {i}"))).count();
        assert_eq!((said + 1, failures.len()), (MOST_FAILURES, MOST_FAILURES));
        let error = nameless(&Error::Missing("a server's words".into())).to_string();
        assert!(!error.contains("words"), "{error}");
    }
}
