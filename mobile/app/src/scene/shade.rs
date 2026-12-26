//! The shadows of trees, houses and everything else that stands still, after the client's
//! `pipeline_shadowmap.xml` and `ShadowProjector.fxo`: a picture of the world's depth as the sun sees it.
//! It is drawn again only when the camera or the sun has moved on or more has loaded. Who walks about casts
//! none, and it goes with the other extras where the device is too slow.
use super::{Globals, Instance, Kind, Layouts, ModelVertex, Placed, Sphere, Stats, Stream, bind_group, draw_part, once};
use crate::gpu::{DEPTH, Gpu};
use bytemuck::Zeroable;
use glam::{Mat4, Vec3, Vec4};
use std::sync::Arc;

/// (R) Metres from the camera to the edge of the shadows, and how far they reach towards the sun and away.
const HALF: f32 = 56.0;
const DEEP: f32 = 150.0;
const PIXELS: u32 = 1536;
/// (R) The camera goes so many metres before they are drawn again.
const STEP: f32 = 6.0;
/// (R) And the sun turns so far, as the cosine: half a degree.
const TURN: f32 = 0.99996;

pub struct Shade {
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    instances: Stream,
    pipelines: [wgpu::RenderPipeline; 2],
    /// Where the camera, the sun and how many objects were when it was drawn, and the way from the world into it.
    drawn: Option<(Vec3, Vec3, usize, Mat4)>,
}

/// From the world into the picture: x and y from -1 to 1, z from 0 to 1 towards the sun.
fn into_shade(eye: Vec3, to_sun: Vec3) -> Mat4 {
    let up = if to_sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let turn = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -to_sun, up);
    // In whole texels, or the edges would crawl whenever it is drawn again.
    let texel = 2.0 * HALF / PIXELS as f32;
    let middle = turn.transform_point3(eye);
    let middle = Vec3::new((middle.x / texel).round() * texel, (middle.y / texel).round() * texel, middle.z);
    Mat4::from_cols(
        Vec4::new(1.0 / HALF, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / HALF, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 0.5 / DEEP, 0.0),
        Vec4::new(-middle.x / HALF, -middle.y / HALF, 0.5 - middle.z * 0.5 / DEEP, 1.0),
    ) * turn
}

impl Shade {
    pub fn new(gpu: &Gpu, layouts: &Layouts, globals: wgpu::Buffer) -> Self {
        let shader = gpu.device.create_shader_module(wgpu::include_wgsl!("../shader.wgsl"));
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shade"),
            bind_group_layouts: &[Some(&layouts.lone_globals), Some(&layouts.material)],
            immediate_size: 0,
        });
        // The solid ones need no colour, so no fragment shader; leaves have holes.
        let pipelines = [None, Some("shade_fs")].map(|fs| {
            let vertex = wgpu::VertexState {
                module: &shader,
                entry_point: Some("model_vs"),
                compilation_options: Default::default(),
                buffers: &[Some(ModelVertex::layout()), Some(Placed::layout())],
            };
            gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shade"),
                layout: Some(&layout),
                vertex,
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: fs.is_none().then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: fs.map(|fs| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..Default::default()
        });
        let view = gpu.target(DEPTH, (PIXELS, PIXELS), 1).create_view(&Default::default());
        Self { view, sampler, globals, instances: Stream::new(gpu, 1 << 16), pipelines, drawn: None }
    }

    /// Draw it if it is no longer right, and give the way into it.
    pub fn update(
        &mut self,
        gpu: &Gpu,
        layouts: &Layouts,
        samplers: &[&wgpu::Sampler],
        (eye, to_sun): (Vec3, Vec3),
        instances: &[&Instance],
        stats: &mut Stats,
    ) -> Mat4 {
        let still = || instances.iter().copied().filter(|i| i.id != 0);
        let count_now = still().count();
        if let Some((at, sun, count, way)) = self.drawn
            && at.distance(eye) < STEP
            && sun.dot(to_sun) > TURN
            && count == count_now
        {
            return way;
        }
        let way = into_shade(eye, to_sun);
        self.drawn = Some((eye, to_sun, count_now, way));
        let inside = |s: &Sphere| {
            let at = way.transform_point3(s.center);
            let gap = s.radius / HALF;
            at.x.abs() < 1.0 + gap && at.y.abs() < 1.0 + gap
        };
        let mut seen: Vec<_> = still().filter(|i| inside(&i.bounds)).collect();
        once(&mut seen);
        let placed: Vec<_> = seen.iter().map(|i| Placed { placement: i.placement, lamps: 0 }).collect();
        self.instances.write(gpu, bytemuck::cast_slice(&placed));
        gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&Globals { view_proj: way, ..Globals::zeroed() }));
        let globals = bind_group(gpu, &layouts.lone_globals, Some(&self.globals), samplers, &[]);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &globals, &[]);
        for (solid, pipeline) in [Kind::Opaque, Kind::Cutout].into_iter().zip(&self.pipelines) {
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(1, self.instances.buffer.slice(..));
            let mut first = 0;
            for run in seen.chunk_by(|a, b| Arc::ptr_eq(&a.model, &b.model)) {
                let range = first..first + run.len() as u32;
                first = range.end;
                for part in run[0].model.parts.iter().filter(|p| p.kind == solid && p.shades) {
                    draw_part(&mut pass, &run[0].model, part, range.clone(), &mut |indices, count| stats.add(indices, count));
                }
            }
        }
        drop(pass);
        gpu.queue.submit([encoder.finish()]);
        way
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_nearer_to_the_sun_is_in_front() {
        let (eye, to_sun) = (Vec3::new(-1900.0, -40.0, 440.0), Vec3::new(0.5, 0.7, -0.4).normalize());
        let way = into_shade(eye, to_sun);
        let (ground, leaf) = (way.transform_point3(eye), way.transform_point3(eye + to_sun * 20.0));
        assert!(ground.truncate().length() < 1e-3 && ground.truncate().distance(leaf.truncate()) < 1e-3);
        assert!(0.0 < ground.z && ground.z < leaf.z && leaf.z < 1.0);
        for sun in [Vec3::Y, Vec3::X] {
            assert!(into_shade(eye, sun).is_finite());
        }
    }
}
