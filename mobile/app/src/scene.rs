//! What is on the graphics card and how one frame is drawn: sky, terrain, placed models,
//! characters and the on-screen controls, all in one render pass.
use crate::{
    effects::Drawn,
    gpu::{DEPTH, Gpu, SAMPLES},
    hud::Layer,
    icons::Picture,
    pace::Detail,
    stage::Paint,
};
use bytemuck::{Pod, Zeroable};
use fr_assets::{
    Image,
    dme::{self, Beam, Kind},
    terrain::Lamp,
};
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::{borrow::Cow, f32::consts::PI, ops::Range, sync::Arc};

mod shade;
use shade::Shade;

/// Skeletons in the packs stay below this.
pub const MAX_BONES: usize = 128;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [i8; 4],
    pub color: [u8; 4],
    /// What the lamps around give this place.
    pub glow: [u8; 4],
    pub uv: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ModelVertex {
    pub position: [f32; 3],
    pub normal: [i8; 4],
    pub uv: [f32; 4],
    pub weights: [u8; 4],
    pub bones: [u8; 4],
}

impl ModelVertex {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        const PARTS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Float32x4,
            3 => Unorm8x4, 4 => Uint8x4];
        let array_stride = size_of::<Self>() as u64;
        wgpu::VertexBufferLayout { array_stride, step_mode: wgpu::VertexStepMode::Vertex, attributes: &PARTS }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct HudVertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub shape: [f32; 3],
}

/// A corner of something simple painted in the world: `uv`, `color` and `shape` as in [`HudVertex`].
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PaintVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub shape: [f32; 3],
}

/// A four-cornered piece of an effect: a particle, or a stretch of a ribbon from `start` to `end`. The
/// picture runs along it from `u0` to `u1`, and across from `+side` to `-side`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct EffectQuad {
    pub start: [f32; 3],
    pub u0: f32,
    pub end: [f32; 3],
    pub u1: f32,
    pub side0: [f32; 3],
    /// Metres that it counts as nearer to the camera.
    pub bias: f32,
    pub side1: [f32; 3],
    pub _pad: f32,
    pub color0: [f32; 4],
    pub color1: [f32; 4],
}

/// Rows of a placement matrix.
type Placement = [[f32; 4]; 3];

/// An object as the graphics card gets it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Placed {
    placement: Placement,
    /// One bit for each lamp of the frame that reaches it.
    lamps: u32,
}

impl Placed {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        const PARTS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
            8 => Uint32];
        let array_stride = size_of::<Self>() as u64;
        wgpu::VertexBufferLayout { array_stride, step_mode: wgpu::VertexStepMode::Instance, attributes: &PARTS }
    }
}

pub fn placement(m: Mat4) -> Placement {
    [m.row(0).to_array(), m.row(1).to_array(), m.row(2).to_array()]
}

pub fn snorm(n: [f32; 3]) -> [i8; 4] {
    let [x, y, z] = n.map(|v| (v.clamp(-1.0, 1.0) * 127.0).round() as i8);
    [x, y, z, 0]
}

/// A place in the world to test against the view.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f32,
}

/// One tile of ground.
pub struct Tile {
    pub indices: Range<u32>,
    pub bounds: Sphere,
    pub layers: wgpu::BindGroup,
    /// Held so that the next tile finds them in the cache.
    pub _textures: Vec<Arc<wgpu::TextureView>>,
}

pub struct Terrain {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub tiles: Vec<Tile>,
}

pub struct Mesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
}

/// The triangles of one material of a model.
pub struct Part {
    pub mesh: usize,
    pub indices: Vec<Range<u32>>,
    pub kind: Kind,
    /// Whether it casts a shadow.
    pub shades: bool,
    /// Of a light beam: metres over which it ends before other things; else 0.
    pub z_range: f32,
    pub material: wgpu::BindGroup,
    /// Held so that the next model finds them in the cache.
    pub _textures: Vec<Arc<wgpu::TextureView>>,
}

impl Part {
    fn solid(&self) -> bool {
        matches!(self.kind, Kind::Opaque | Kind::Cutout)
    }
}

/// A model file: what is on the graphics card, and the rest of it without the vertices.
pub struct Geometry {
    pub model: dme::Model,
    pub meshes: Vec<Mesh>,
}

pub struct Model {
    pub geometry: Arc<Geometry>,
    pub parts: Vec<Part>,
    pub bounds: Sphere,
}

pub struct Instance {
    pub model: Arc<Model>,
    pub placement: Placement,
    pub bounds: Sphere,
    /// What stands here. Objects on a chunk border are in both chunks; only one is drawn. 0 for what the app
    /// moves about.
    pub id: u64,
}

/// Drop the second copies, and put the same models next to each other. The copies come first: each may have a
/// model of its own, as light beams do.
fn once(seen: &mut Vec<&Instance>) {
    seen.sort_by_key(|i| i.id);
    seen.dedup_by(|a, b| a.id != 0 && a.id == b.id);
    seen.sort_by_key(|i| (Arc::as_ptr(&i.model), i.id));
}

/// A skinned model with its bone matrices.
pub struct Skinned {
    pub model: Arc<Model>,
    pub palette: wgpu::Buffer,
    pub group: wgpu::BindGroup,
}

pub struct Camera {
    pub eye: Vec3,
    pub forward: Vec3,
    pub fov_y: f32,
}

impl Camera {
    fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(self.eye, self.forward, Vec3::Y)
    }

    /// An infinite far plane and reversed depth.
    fn projection(&self, aspect: f32) -> Mat4 {
        let f = 1.0 / (self.fov_y * 0.5).tan();
        Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, -1.0),
            Vec4::new(0.0, 0.0, NEAR, 0.0),
        )
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }
}

/// The light, fog and sky at one time of day.
pub struct Environment {
    pub to_sun: Vec3,
    pub sun_color: Vec3,
    pub ambient: f32,
    pub fog_color: Vec3,
    /// Near and far of the fog, then of the fade into the sky.
    pub fog_range: Vec4,
    pub ambient_map: wgpu::TextureView,
    pub dome_map: wgpu::TextureView,
    /// At most two are drawn: one goes while the other comes.
    pub rings: Vec<Ring>,
    /// How bright the sun is in ground of each gloss (down), by how squarely it is mirrored (across).
    pub glint_map: wgpu::TextureView,
}

/// The picture around the horizon.
#[derive(Clone)]
pub struct Ring {
    pub map: Arc<wgpu::TextureView>,
    /// Tint and opacity.
    pub color: Vec4,
    /// Bottom and top, in degrees.
    pub range: Vec2,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    to_ray: Mat4,
    camera: Vec4,
    sun: Vec4,
    sun_color: Vec4,
    fog_color: Vec4,
    fog_range: Vec4,
    /// Of both horizon pictures.
    ring_color: [Vec4; 2],
    ring_range: [Vec4; 2],
    screen: Vec4,
    camera_up: Vec4,
    player: Vec4,
    /// From the world into the picture of the shadows, see [`shade`].
    shade: Mat4,
    /// Where each lamp is, and 1 / how far it shines; its colour.
    lamps: [[Vec4; 2]; LAMPS],
    cells: [u32; CELLS.0 * CELLS.1],
}

/// (R) At most so many lamps shine on objects and people, the nearest to the camera. On the ground all do:
/// there their light is in the files.
const LAMPS: usize = 12;
/// (R) And so many where the device is too slow for more.
const FEW_LAMPS: usize = 4;

/// The lamps for the shader. The farthest go out slowly, or they would jump as the camera moves on.
/// Those that shine on nothing in view are left out. `extras`: how much of what more than the few give.
fn nearest(lamps: &[&Lamp], extras: f32, eye: Vec3, frustum: &Frustum) -> [[Vec4; 2]; LAMPS] {
    // How far the camera is from what a lamp shines on.
    let mut near: Vec<(f32, &Lamp)> =
        lamps.iter().map(|&lamp| (Vec3::from(lamp.position).distance(eye) - lamp.range, lamp)).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    // One on the border of two chunks is in both.
    near.dedup_by(|a, b| a.1 == b.1);
    let end = |most: usize| near.get(most).map_or(f32::INFINITY, |(gap, _)| *gap);
    let (few, all) = (end(FEW_LAMPS), end(LAMPS));
    let most = if extras > 0.0 { LAMPS } else { FEW_LAMPS };
    let mut out = [[Vec4::ZERO; 2]; LAMPS];
    let seen = |(_, lamp): &(f32, &Lamp)| frustum.sees(&Sphere { center: lamp.position.into(), radius: lamp.range });
    for (slot, (gap, lamp)) in out.iter_mut().zip(near.into_iter().take(most).filter(seen)) {
        let share = |end: f32| ((end - gap) / lamp.range).clamp(0.0, 1.0);
        let share = share(few) + (share(all) - share(few)) * extras;
        *slot = [Vec3::from(lamp.position).extend(1.0 / lamp.range), (Vec3::from(lamp.color) * share).extend(0.0)];
    }
    out
}

/// The lamps, as bits, that reach something of this size. Each pixel of it asks only those.
fn reaching(lamps: &[[Vec4; 2]; LAMPS], body: &Sphere) -> u32 {
    let reaches = |at: Vec4| at.w > 0.0 && at.truncate().distance(body.center) < body.radius + 1.0 / at.w;
    lamps.iter().enumerate().filter(|(_, [at, _])| reaches(*at)).fold(0, |bits, (i, _)| bits | 1 << i)
}

/// The picture has so many cells across and down, each with the lamps that can shine on what it shows.
const CELLS: (usize, usize) = (32, 16);

/// For each cell, row by row, the lamps as bits. A lamp also shines on what stands before it, as the
/// shader counts, so its cells are those that its ball would cover. `to_ray` as in [`Globals`].
fn in_cells(lamps: &[[Vec4; 2]; LAMPS], eye: Vec3, to_ray: Mat4) -> [u32; CELLS.0 * CELLS.1] {
    let ray = |x: f32, y: f32| (to_ray * Vec4::new(x, y, 0.0, 1.0)).truncate().normalize();
    let step = Vec2::new(2.0 / CELLS.0 as f32, 2.0 / CELLS.1 as f32);
    // From the middle of a cell to its corner; no cell is wider than those in the middle of the picture.
    let half = ray(0.0, 0.0).angle_between(ray(step.x * 0.5, step.y * 0.5));
    let mut out = [0; CELLS.0 * CELLS.1];
    for (bit, [at, _]) in lamps.iter().enumerate().filter(|(_, [at, _])| at.w > 0.0) {
        let (way, range) = (at.truncate() - eye, 1.0 / at.w);
        let distance = way.length();
        // Seen from inside, the ball covers everything.
        let inside = distance <= range;
        let least = if inside { -1.0 } else { ((range / distance).asin() + half).min(PI).cos() * distance };
        for (i, cell) in out.iter_mut().enumerate() {
            let middle = Vec2::new((i % CELLS.0) as f32, (i / CELLS.0) as f32) + 0.5;
            if inside || ray(middle.x * step.x - 1.0, 1.0 - middle.y * step.y).dot(way) >= least {
                *cell |= 1 << bit;
            }
        }
    }
    out
}

const NEAR: f32 = 0.1;

/// Bind group layouts, needed wherever something is uploaded.
pub struct Layouts {
    globals: wgpu::BindGroupLayout,
    /// The same without the pictures, to draw one of them with.
    lone_globals: wgpu::BindGroupLayout,
    terrain: wgpu::BindGroupLayout,
    material: wgpu::BindGroupLayout,
    palette: wgpu::BindGroupLayout,
    hud: wgpu::BindGroupLayout,
}

/// `shade`: with the picture of the shadows and its sampler at the end.
fn bind_layout(device: &wgpu::Device, uniform: bool, samplers: u32, textures: u32, shade: bool) -> wgpu::BindGroupLayout {
    use wgpu::{BindingType as B, ShaderStages as S};
    let uniforms = u32::from(uniform);
    let shade = [
        B::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        B::Sampler(wgpu::SamplerBindingType::Comparison),
    ]
    .into_iter()
    .take(if shade { 2 } else { 0 });
    let shade = (uniforms + samplers + textures..)
        .zip(shade)
        .map(|(binding, ty)| wgpu::BindGroupLayoutEntry { binding, visibility: S::FRAGMENT, ty, count: None });
    let entries: Vec<_> = (0..uniforms + samplers + textures)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: if binding < uniforms { S::VERTEX_FRAGMENT } else { S::FRAGMENT },
            ty: if binding < uniforms {
                B::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }
            } else if binding < uniforms + samplers {
                B::Sampler(wgpu::SamplerBindingType::Filtering)
            } else {
                B::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                }
            },
            count: None,
        })
        .chain(shade)
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries })
}

fn bind_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    uniform: Option<&wgpu::Buffer>,
    samplers: &[&wgpu::Sampler],
    textures: &[&wgpu::TextureView],
) -> wgpu::BindGroup {
    bind_group_with(gpu, layout, uniform, samplers, textures, None)
}

fn bind_group_with(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    uniform: Option<&wgpu::Buffer>,
    samplers: &[&wgpu::Sampler],
    textures: &[&wgpu::TextureView],
    shade: Option<&Shade>,
) -> wgpu::BindGroup {
    let resources = uniform
        .map(|buffer| buffer.as_entire_binding())
        .into_iter()
        .chain(samplers.iter().map(|s| wgpu::BindingResource::Sampler(s)))
        .chain(textures.iter().map(|t| wgpu::BindingResource::TextureView(t)))
        .chain(shade.into_iter().flat_map(|shade| {
            [wgpu::BindingResource::TextureView(&shade.view), wgpu::BindingResource::Sampler(&shade.sampler)]
        }));
    let entries: Vec<_> =
        resources.zip(0..).map(|(resource, binding)| wgpu::BindGroupEntry { binding, resource }).collect();
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
}

impl Layouts {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            globals: bind_layout(device, true, 2, 5, true),
            lone_globals: bind_layout(device, true, 2, 0, false),
            terrain: bind_layout(device, true, 0, 6, false),
            material: bind_layout(device, true, 0, 2, false),
            palette: bind_layout(device, true, 0, 0, false),
            hud: bind_layout(device, false, 0, 1, false),
        }
    }

    /// A tile's blend mask, then its five layers with their repeats.
    pub fn terrain(&self, gpu: &Gpu, repeats: [f32; 5], textures: [&wgpu::TextureView; 6]) -> wgpu::BindGroup {
        let [a, b, c, d, e] = repeats;
        let uniform = gpu.buffer(wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&[a, b, c, d, e, 0.0, 0.0, 0.0]));
        bind_group(gpu, &self.terrain, Some(&uniform), &[], &textures)
    }

    /// `mode` is how the tint applies: 1 everywhere, 2 by the diffuse alpha, 3 by the second
    /// texture, 4 by the diffuse alpha with the second texture on top.
    pub fn material(&self, gpu: &Gpu, tint: [f32; 3], mode: u32, textures: [&wgpu::TextureView; 2]) -> wgpu::BindGroup {
        self.shining(gpu, tint, mode, Beam::default(), textures)
    }

    /// The same for what may be a light beam.
    pub fn shining(
        &self,
        gpu: &Gpu,
        tint: [f32; 3],
        mode: u32,
        beam: Beam,
        textures: [&wgpu::TextureView; 2],
    ) -> wgpu::BindGroup {
        /// The client's alpha test, from its `*AlphaTest_Def` shaders.
        const ALPHA_TEST: f32 = 0.78;
        /// (R) Opacity of glass and the like.
        const OPACITY: f32 = 0.8;
        let [r, g, b] = tint;
        let Beam { density, intensity, fall_off, z_range } = beam;
        let uniform = gpu.buffer(
            wgpu::BufferUsages::UNIFORM,
            bytemuck::bytes_of(&[r, g, b, 1.0, mode as f32, ALPHA_TEST, OPACITY, 0.0, density, intensity, fall_off, z_range]),
        );
        bind_group(gpu, &self.material, Some(&uniform), &[], &textures)
    }

    /// A picture for the interface or for painting in the world.
    pub fn picture(&self, gpu: &Gpu, view: &wgpu::TextureView) -> wgpu::BindGroup {
        bind_group(gpu, &self.hud, None, &[], &[view])
    }

    pub fn skinned(&self, gpu: &Gpu, model: Arc<Model>) -> Skinned {
        let palette = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (MAX_BONES * size_of::<Mat4>()) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = bind_group(gpu, &self.palette, Some(&palette), &[], &[]);
        Skinned { model, palette, group }
    }
}

struct Pipelines {
    sky: wgpu::RenderPipeline,
    terrain: wgpu::RenderPipeline,
    /// By [`Kind`].
    rigid: [wgpu::RenderPipeline; 5],
    skinned: [wgpu::RenderPipeline; 5],
    hud: wgpu::RenderPipeline,
    /// The same on a picture that is finished, without depth.
    over: wgpu::RenderPipeline,
    paint: wgpu::RenderPipeline,
    /// Covering, screen and multiply.
    effect: [wgpu::RenderPipeline; 3],
}

impl Pipelines {
    fn new(device: &wgpu::Device, layouts: &Layouts, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let build = |name: &str,
                     [vs, fs]: [&str; 2],
                     groups: &[&wgpu::BindGroupLayout],
                     buffers: &[Option<wgpu::VertexBufferLayout>],
                     blend: Option<wgpu::BlendState>,
                     depth: (bool, wgpu::CompareFunction),
                     cull: Option<wgpu::Face>| {
            let over = name == "over";
            let groups: Vec<_> = [&layouts.globals].into_iter().chain(groups.iter().copied()).map(Some).collect();
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &groups,
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: (!over).then(|| wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(depth.0),
                    depth_compare: Some(depth.1),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if over { 1 } else { SAMPLES },
                    alpha_to_coverage_enabled: fs.ends_with("cutout_fs"),
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::{BlendFactor as Factor, BlendState as Blend, CompareFunction as Compare, Face, VertexStepMode as Step};
        let terrain =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Unorm8x4, 3 => Unorm8x4,
                4 => Float32x4];
        let hud = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x3];
        let paint = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x3];
        let effect = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4];
        fn buffer<T>(attributes: &[wgpu::VertexAttribute], step_mode: Step) -> Option<wgpu::VertexBufferLayout<'_>> {
            Some(wgpu::VertexBufferLayout { array_stride: size_of::<T>() as u64, step_mode, attributes })
        }
        let models = |vs: &str, groups: &[&wgpu::BindGroupLayout], buffers: &[Option<wgpu::VertexBufferLayout>]| {
            // Reversed depth: nearer is greater.
            let kinds: [(&str, Option<Blend>, bool, Option<Face>); 5] = [
                ("opaque_fs", None, true, Some(Face::Back)),
                ("cutout_fs", None, true, None),
                ("blend_fs", Some(Blend::ALPHA_BLENDING), false, None),
                // Only its far side, seen from within (client: `CullMode` in `LightBeam_Def.fxo`).
                ("beam_fs", Some(Blend::PREMULTIPLIED_ALPHA_BLENDING), false, Some(Face::Front)),
                ("water_fs", Some(Blend::ALPHA_BLENDING), false, None),
            ];
            kinds.map(|(fs, blend, write, cull)| {
                let own = format!("skin_{fs}");
                let fs = if vs == "skin_vs" && !matches!(fs, "beam_fs" | "water_fs") { &own } else { fs };
                build(fs, [vs, fs], groups, buffers, blend, (write, Compare::Greater), cull)
            })
        };
        let model = Some(ModelVertex::layout());
        let hud = |name| {
            let buffers = &[buffer::<HudVertex>(&hud, Step::Vertex)];
            let blend = Some(Blend::ALPHA_BLENDING);
            build(name, ["hud_vs", "hud_fs"], &[&layouts.hud], buffers, blend, (false, Compare::Always), None)
        };
        Self {
            sky: build("sky", ["sky_vs", "sky_fs"], &[], &[], None, (false, Compare::GreaterEqual), None),
            terrain: build(
                "terrain",
                ["terrain_vs", "terrain_fs"],
                &[&layouts.terrain],
                &[buffer::<TerrainVertex>(&terrain, Step::Vertex)],
                None,
                (true, Compare::Greater),
                Some(Face::Back),
            ),
            rigid: models(
                "model_vs",
                &[&layouts.material],
                &[model.clone(), Some(Placed::layout())],
            ),
            skinned: models("skin_vs", &[&layouts.material, &layouts.palette], &[model]),
            hud: hud("hud"),
            over: hud("over"),
            paint: build(
                "paint",
                ["paint_vs", "hud_fs"],
                &[&layouts.hud],
                &[buffer::<PaintVertex>(&paint, Step::Vertex)],
                Some(Blend::ALPHA_BLENDING),
                (false, Compare::Greater),
                None,
            ),
            // Client: the three rows of blend states in `SpriteParticle_2.fxo`.
            effect: [(Factor::One, Factor::OneMinusSrcAlpha), (Factor::One, Factor::OneMinusSrc), (Factor::Dst, Factor::OneMinusSrcAlpha)]
                .map(|(src_factor, dst_factor)| {
                    let color = wgpu::BlendComponent { src_factor, dst_factor, operation: wgpu::BlendOperation::Add };
                    build(
                        "effect",
                        ["effect_vs", "effect_fs"],
                        &[&layouts.material],
                        &[buffer::<EffectQuad>(&effect, Step::Instance)],
                        Some(Blend { color, alpha: wgpu::BlendComponent::OVER }),
                        (false, Compare::Greater),
                        None,
                    )
                }),
        }
    }
}

/// A buffer rewritten every frame that grows when it must.
struct Stream {
    buffer: wgpu::Buffer,
}

impl Stream {
    fn new(gpu: &Gpu, size: u64) -> Self {
        let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let descriptor = wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false };
        Self { buffer: gpu.device.create_buffer(&descriptor) }
    }

    fn write(&mut self, gpu: &Gpu, bytes: &[u8]) {
        if bytes.len() as u64 > self.buffer.size() {
            *self = Self::new(gpu, (bytes.len() as u64).next_power_of_two());
        }
        gpu.queue.write_buffer(&self.buffer, 0, bytes);
    }
}

/// The view volume, without a far plane.
pub struct Frustum([Vec4; 5]);

impl Frustum {
    pub fn new(view_proj: Mat4) -> Self {
        let [x, y, z, w] = [0, 1, 2, 3].map(|i| view_proj.row(i));
        Self([w + x, w - x, w + y, w - y, w - z].map(|p| p / p.truncate().length().max(1e-6)))
    }

    pub fn sees(&self, s: &Sphere) -> bool {
        self.0.iter().all(|p| p.truncate().dot(s.center) + p.w >= -s.radius)
    }
}

/// (R) Metres: wings and what is on the back stay whole.
const BEFORE: f32 = 0.9;

/// Everything one frame shows.
pub struct Frame<'a> {
    pub camera: Camera,
    /// The middle of the player, when nobody between the camera and them is to hide them.
    pub player: Option<Vec3>,
    pub environment: Option<&'a Environment>,
    pub terrain: Vec<&'a Terrain>,
    pub lamps: Vec<&'a Lamp>,
    pub instances: Vec<&'a Instance>,
    pub characters: Vec<&'a Skinned>,
    /// Simple shapes in the world, by picture (`None`: the letters).
    pub paint: Option<&'a Paint>,
    pub effects: Drawn,
    pub hud: Layer,
    /// Pixels per point, for the interface's clips.
    pub scale: f32,
    pub letters: &'a wgpu::BindGroup,
    pub time: f32,
    pub detail: Detail,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub draws: u32,
    pub triangles: u32,
}

impl Stats {
    fn add(&mut self, indices: &Range<u32>, instances: usize) {
        self.draws += 1;
        self.triangles += indices.len() as u32 / 3 * instances as u32;
    }
}

pub struct Scene {
    gpu: Arc<Gpu>,
    pub layouts: Arc<Layouts>,
    pipelines: Pipelines,
    globals: wgpu::Buffer,
    /// For the interface, when the world is drawn smaller than it.
    over_globals: wgpu::Buffer,
    samplers: [wgpu::Sampler; 2],
    shade: Shade,
    blank: wgpu::TextureView,
    instances: Stream,
    hud: Stream,
    paint: Stream,
    effects: Stream,
    /// Multisampled colour and depth, for the size last drawn.
    targets: Option<((u32, u32), [wgpu::TextureView; 2])>,
    /// The same for portraits, while there are some to paint.
    easel: Option<((u32, u32), [wgpu::TextureView; 2])>,
    /// The world drawn smaller, and the same to draw it with.
    small: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    format: wgpu::TextureFormat,
}

impl Scene {
    pub fn new(gpu: Arc<Gpu>, format: wgpu::TextureFormat) -> Self {
        let layouts = Arc::new(Layouts::new(&gpu.device));
        let sampler = |mode, anisotropy_clamp| {
            gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: mode,
                address_mode_v: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp,
                ..Default::default()
            })
        };
        let globals = || {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size_of::<Globals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let blank = Image { format: fr_assets::Format::Rgba8, width: 1, height: 1, mips: vec![vec![255; 4]] };
        Self {
            pipelines: Pipelines::new(&gpu.device, &layouts, format),
            globals: globals(),
            over_globals: globals(),
            shade: Shade::new(&gpu, &layouts, globals()),
            samplers: [sampler(wgpu::AddressMode::Repeat, 4), sampler(wgpu::AddressMode::ClampToEdge, 1)],
            blank: gpu.texture(&blank).expect("every device takes one texel"),
            instances: Stream::new(&gpu, 1 << 18),
            hud: Stream::new(&gpu, 1 << 16),
            paint: Stream::new(&gpu, 1 << 12),
            effects: Stream::new(&gpu, 1 << 16),
            targets: None,
            easel: None,
            small: None,
            layouts,
            format,
            gpu,
        }
    }

    /// Draw something small into a picture of its own for the interface.
    pub fn portrait(&mut self, frame: &Frame, side: u32) -> Picture {
        let view = self.gpu.target(self.format, (side, side), 1).create_view(&Default::default());
        std::mem::swap(&mut self.targets, &mut self.easel);
        self.draw(frame, &view, (side, side));
        std::mem::swap(&mut self.targets, &mut self.easel);
        Picture { group: self.layouts.picture(&self.gpu, &view), aspect: 1.0 }
    }

    /// There are no more portraits to paint for now.
    pub fn put_easel_away(&mut self) {
        self.easel = None;
    }

    pub fn draw(&mut self, frame: &Frame, target: &wgpu::TextureView, whole: (u32, u32)) -> Stats {
        let gpu = self.gpu.clone();
        let mut stats = Stats::default();
        // The world may be drawn smaller than the screen; the interface never is.
        let smaller = frame.detail.size < 1.0;
        let part = |pixels: u32| ((pixels as f32 * frame.detail.size).round() as u32).max(1);
        let size = if smaller { (part(whole.0), part(whole.1)) } else { whole };
        let eye = frame.camera.eye;
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let (view, projection) = (frame.camera.view(), frame.camera.projection(aspect));
        let view_proj = projection * view;
        let mut turn = view;
        turn.w_axis = Vec4::W;

        let frustum = Frustum::new(view_proj);
        let to_ray = (projection * turn).inverse();
        let lamps = nearest(&frame.lamps, frame.detail.extras, eye, &frustum);
        let mut globals = Globals {
            view_proj,
            to_ray,
            camera: eye.extend(1.0),
            screen: Vec4::new(size.0 as f32, size.1 as f32, frame.time, 0.0),
            camera_up: view.row(1).truncate().extend(0.0),
            player: frame.player.map_or(Vec4::ZERO, |at| at.extend(BEFORE)),
            cells: in_cells(&lamps, eye, to_ray),
            lamps,
            ..Globals::zeroed()
        };
        let mut maps = [&self.blank; 5];
        let mut reach = f32::INFINITY;
        if let Some(e) = frame.environment {
            globals.sun = e.to_sun.extend(frame.detail.extras);
            globals.sun_color = e.sun_color.extend(0.0);
            globals.fog_color = e.fog_color.extend(e.ambient);
            globals.fog_range = e.fog_range;
            (maps[0], maps[1]) = (&e.ambient_map, &e.dome_map);
            for (i, ring) in e.rings.iter().take(2).enumerate() {
                (globals.ring_color[i], globals.ring_range[i]) = (ring.color, ring.range.extend(0.0).extend(0.0));
                maps[2 + i] = &ring.map;
            }
            maps[4] = &e.glint_map;
            reach = e.fog_range.w;
        }
        let samplers = &self.samplers.each_ref();
        if let Some(e) = frame.environment.filter(|e| frame.detail.extras > 0.0 && e.to_sun.y > 0.0) {
            globals.camera_up.w = frame.detail.extras;
            let sun = (eye, e.to_sun);
            globals.shade = self.shade.update(&gpu, &self.layouts, samplers, sun, &frame.instances, &mut stats);
        }
        gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        let shared = bind_group_with(&gpu, &self.layouts.globals, Some(&self.globals), samplers, &maps, Some(&self.shade));

        let visible = |s: &Sphere| {
            // Smaller than this share of the view, an object is not worth drawing.
            const SMALL: f32 = 0.004;
            let distance = s.center.distance(eye);
            distance - s.radius < reach && s.radius > distance * SMALL && frustum.sees(s)
        };
        let mut seen: Vec<&Instance> = frame.instances.iter().copied().filter(|i| visible(&i.bounds)).collect();
        once(&mut seen);
        let placed = |i: &&Instance| Placed { placement: i.placement, lamps: reaching(&globals.lamps, &i.bounds) };
        let placements: Vec<Placed> = seen.iter().map(placed).collect();
        self.instances.write(&gpu, bytemuck::cast_slice(&placements));
        let mut hud = Cow::from(&frame.hud.vertices);
        if smaller {
            let corner = |(x, y): (f32, f32)| HudVertex {
                position: [x * whole.0 as f32, y * whole.1 as f32],
                uv: [x, y],
                color: [1.0; 4],
                shape: [3.0, 0.0, 0.0],
            };
            hud.to_mut().extend([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)].map(corner));
        }
        self.hud.write(&gpu, bytemuck::cast_slice(&hud));
        if let Some(paint) = frame.paint {
            self.paint.write(&gpu, bytemuck::cast_slice(&paint.vertices));
        }

        self.effects.write(&gpu, bytemuck::cast_slice(&frame.effects.quads));

        if self.targets.as_ref().is_none_or(|(made, _)| *made != size) {
            let make = |format| gpu.target(format, size, SAMPLES).create_view(&Default::default());
            self.targets = Some((size, [make(self.format), make(DEPTH)]));
            self.small = None;
        }
        if smaller && self.small.is_none() {
            let view = gpu.target(self.format, size, 1).create_view(&Default::default());
            let group = bind_group(&gpu, &self.layouts.hud, None, &[], &[&view]);
            self.small = Some((view, group));
        }
        let small = self.small.as_ref().filter(|_| smaller);
        let Some((_, [color, depth])) = &self.targets else { return stats };

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: Some(small.map_or(target, |(view, _)| view)),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.10, g: 0.16, b: 0.24, a: 1.0 }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &shared, &[]);
        let mut count = |indices: &Range<u32>, instances: usize| stats.add(indices, instances);

        // Characters and solid objects hide ground, so they go first.
        for solid in [Kind::Opaque, Kind::Cutout] {
            pass.set_pipeline(&self.pipelines.skinned[solid as usize]);
            for skinned in &frame.characters {
                pass.set_bind_group(2, &skinned.group, &[]);
                for part in skinned.model.parts.iter().filter(|p| p.kind == solid) {
                    draw_part(&mut pass, &skinned.model, part, 0..1, &mut count);
                }
            }
            pass.set_pipeline(&self.pipelines.rigid[solid as usize]);
            pass.set_vertex_buffer(1, self.instances.buffer.slice(..));
            let mut first = 0;
            for run in seen.chunk_by(|a, b| Arc::ptr_eq(&a.model, &b.model)) {
                let range = first..first + run.len() as u32;
                first = range.end;
                for part in run[0].model.parts.iter().filter(|p| p.kind == solid) {
                    draw_part(&mut pass, &run[0].model, part, range.clone(), &mut count);
                }
            }
        }
        pass.set_pipeline(&self.pipelines.terrain);
        for terrain in &frame.terrain {
            pass.set_vertex_buffer(0, terrain.vertices.slice(..));
            pass.set_index_buffer(terrain.indices.slice(..), wgpu::IndexFormat::Uint32);
            for tile in terrain.tiles.iter().filter(|t| visible(&t.bounds)) {
                pass.set_bind_group(1, &tile.layers, &[]);
                pass.draw_indexed(tile.indices.clone(), 0, 0..1);
                count(&tile.indices, 1);
            }
        }
        if frame.environment.is_some() {
            pass.set_pipeline(&self.pipelines.sky);
            pass.draw(0..3, 0..1);
        }
        // What shows through goes last, far to near.
        let mut clear: Vec<(f32, u32, &Instance)> = (0..)
            .zip(&seen)
            .filter(|(_, i)| i.model.parts.iter().any(|p| !p.solid()))
            .map(|(n, i)| (i.bounds.center.distance(eye), n, *i))
            .collect();
        clear.sort_by(|a, b| b.0.total_cmp(&a.0));
        pass.set_vertex_buffer(1, self.instances.buffer.slice(..));
        for (_, n, instance) in clear {
            for part in instance.model.parts.iter().filter(|p| !p.solid()) {
                pass.set_pipeline(&self.pipelines.rigid[part.kind as usize]);
                draw_part(&mut pass, &instance.model, part, n..n + 1, &mut count);
            }
        }
        for skinned in &frame.characters {
            pass.set_bind_group(2, &skinned.group, &[]);
            for part in skinned.model.parts.iter().filter(|p| !p.solid()) {
                pass.set_pipeline(&self.pipelines.skinned[part.kind as usize]);
                draw_part(&mut pass, &skinned.model, part, 0..1, &mut count);
            }
        }
        if !frame.effects.runs.is_empty() {
            pass.set_vertex_buffer(0, self.effects.buffer.slice(..));
            for (quads, material, blend) in &frame.effects.runs {
                pass.set_pipeline(&self.pipelines.effect[*blend as usize]);
                pass.set_bind_group(1, &**material, &[]);
                pass.draw(0..6, quads.clone());
                count(&(0..6), quads.len());
            }
        }
        if let Some(paint) = frame.paint.filter(|paint| !paint.runs.is_empty()) {
            pass.set_pipeline(&self.pipelines.paint);
            pass.set_vertex_buffer(0, self.paint.buffer.slice(..));
            for (vertices, picture) in &paint.runs {
                pass.set_bind_group(1, picture.as_ref().map_or(frame.letters, |p| &p.group), &[]);
                pass.draw(vertices.clone(), 0..1);
            }
        }
        pass.set_pipeline(&self.pipelines.hud);
        if let Some((_, picture)) = small {
            drop(pass);
            let screen = Vec4::new(whole.0 as f32, whole.1 as f32, frame.time, 0.0);
            let globals = Globals { screen, ..Globals::zeroed() };
            gpu.queue.write_buffer(&self.over_globals, 0, bytemuck::bytes_of(&globals));
            let (globals, blank) = (Some(&self.over_globals), [&self.blank; 5]);
            let shared = bind_group_with(&gpu, &self.layouts.globals, globals, samplers, &blank, Some(&self.shade));
            pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.over);
            pass.set_bind_group(0, &shared, &[]);
            pass.set_bind_group(1, picture, &[]);
            pass.set_vertex_buffer(0, self.hud.buffer.slice(..));
            let first = frame.hud.vertices.len() as u32;
            pass.draw(first..first + 6, 0..1);
        }
        if !frame.hud.runs.is_empty() {
            pass.set_vertex_buffer(0, self.hud.buffer.slice(..));
            let limit = glam::Vec2::new(whole.0 as f32, whole.1 as f32);
            for run in &frame.hud.runs {
                let (min, max) = run.clip.map_or((glam::Vec2::ZERO, limit), |clip| {
                    ((clip.min * frame.scale).clamp(glam::Vec2::ZERO, limit), (clip.max * frame.scale).clamp(glam::Vec2::ZERO, limit))
                });
                let (from, to) = (min.round().as_uvec2(), max.round().as_uvec2());
                if to.x <= from.x || to.y <= from.y {
                    continue;
                }
                pass.set_scissor_rect(from.x, from.y, to.x - from.x, to.y - from.y);
                pass.set_bind_group(1, run.picture.as_ref().map_or(frame.letters, |p| &p.group), &[]);
                pass.draw(run.vertices.clone(), 0..1);
            }
        }
        drop(pass);
        gpu.queue.submit([encoder.finish()]);
        stats
    }
}

fn draw_part(
    pass: &mut wgpu::RenderPass,
    model: &Model,
    part: &Part,
    instances: Range<u32>,
    count: &mut impl FnMut(&Range<u32>, usize),
) {
    let Some(mesh) = model.geometry.meshes.get(part.mesh) else { return };
    pass.set_bind_group(1, &part.material, &[]);
    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
    for indices in &part.indices {
        pass.draw_indexed(indices.clone(), 0, instances.clone());
        count(indices, instances.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_asks_only_the_lamps_that_reach_it() {
        let mut lamps = [[Vec4::ZERO; 2]; LAMPS];
        // Both shine 10 m far.
        lamps[0][0] = Vec4::new(0.0, 0.0, 0.0, 0.1);
        lamps[3][0] = Vec4::new(30.0, 0.0, 0.0, 0.1);
        let bits = |x, radius| reaching(&lamps, &Sphere { center: Vec3::new(x, 0.0, 0.0), radius });
        assert_eq!([bits(11.0, 2.0), bits(15.0, 2.0), bits(15.0, 6.0)], [0b1, 0, 0b1001]);
    }

    #[test]
    fn a_cell_has_the_lamps_that_it_shows() {
        // Looking north (-z) from the origin, 90 degrees wide and high.
        let to_ray = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::ZERO, -Vec4::Z);
        let mut lamps = [[Vec4::ZERO; 2]; LAMPS];
        // 20 m ahead and as far to the left; right here; behind.
        lamps[0][0] = Vec4::new(-20.0, 0.0, -20.0, 0.5);
        lamps[1][0] = Vec4::new(0.0, 1.0, 0.0, 0.5);
        lamps[2][0] = Vec4::new(0.0, 0.0, 20.0, 0.5);
        let cells = in_cells(&lamps, Vec3::ZERO, to_ray);
        let row = 8 * CELLS.0;
        assert_eq!([cells[row], cells[row + 16], cells[row + 31], cells[0]], [0b11, 0b10, 0b10, 0b10]);
    }

    #[test]
    fn the_shader_is_valid() {
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("shader.wgsl")).unwrap();
        let mut validator = wgpu::naga::valid::Validator::new(Default::default(), Default::default());
        validator.validate(&module).unwrap();
    }
}
