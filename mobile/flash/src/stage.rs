//! What the movies share on the graphics device, and the texture each one draws into.
use ruffle_render_wgpu::{
    descriptors::Descriptors,
    target::{RenderTarget, RenderTargetFrame},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A place on the target, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Made once: Ruffle's shaders and pipelines, and the pipeline that lays movies over the game.
pub struct Stage {
    pub(crate) descriptors: Arc<Descriptors>,
    overlay: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

const OVERLAY: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
struct Corner { @builtin(position) at: vec4f, @location(0) uv: vec2f }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Corner {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    return Corner(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fragment(in: Corner) -> @location(0) vec4f { return textureSample(picture, linear, in.uv); }
";

impl Stage {
    /// `format` and `samples` are those of the passes that `Movie::draw` gets. `depth` is the
    /// format of their depth buffer, if they have one.
    pub fn new(
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        depth: Option<wgpu::TextureFormat>,
    ) -> Self {
        let descriptors =
            Descriptors::new(instance.clone(), adapter.clone(), device.clone(), queue.clone());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("movie overlay"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY.into()),
        });
        let overlay = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("movie overlay"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: depth.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { descriptors: Arc::new(descriptors), overlay, sampler }
    }
}

/// The texture of one movie, shared with Ruffle's renderer, which owns its target.
pub(crate) struct Canvas {
    texture: Rc<RefCell<wgpu::Texture>>,
    bind: wgpu::BindGroup,
}

impl Canvas {
    pub fn new(stage: &Stage, size: (u32, u32)) -> Self {
        let texture = texture(&stage.descriptors.device, size);
        let bind = bind(stage, &texture);
        Self { texture: Rc::new(RefCell::new(texture)), bind }
    }

    pub fn target(&self) -> Target {
        Target(self.texture.clone())
    }

    pub fn resize(&mut self, stage: &Stage, size: (u32, u32)) {
        let texture = texture(&stage.descriptors.device, size);
        self.bind = bind(stage, &texture);
        *self.texture.borrow_mut() = texture;
    }

    pub fn texture(&self) -> wgpu::Texture {
        self.texture.borrow().clone()
    }

    pub fn draw(&self, stage: &Stage, pass: &mut wgpu::RenderPass, at: Rect) {
        pass.set_viewport(at.x, at.y, at.width, at.height, 0.0, 1.0);
        pass.set_pipeline(&stage.overlay);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..4, 0..1);
    }
}

fn texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("movie"),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn bind(stage: &Stage, texture: &wgpu::Texture) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    stage.descriptors.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("movie"),
        layout: &stage.overlay.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&stage.sampler),
            },
        ],
    })
}

/// What Ruffle draws into: the movie's own texture.
#[derive(Debug)]
pub(crate) struct Target(Rc<RefCell<wgpu::Texture>>);

#[derive(Debug)]
pub(crate) struct Frame(wgpu::TextureView);

impl RenderTargetFrame for Frame {
    fn into_view(self) -> wgpu::TextureView {
        self.0
    }

    fn view(&self) -> &wgpu::TextureView {
        &self.0
    }
}

impl RenderTarget for Target {
    type Frame = Frame;

    fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        // `Canvas::resize` came first; this is only for a size it did not choose.
        if (self.width(), self.height()) != (width, height) {
            *self.0.borrow_mut() = texture(device, (width, height));
        }
    }

    fn format(&self) -> wgpu::TextureFormat {
        FORMAT
    }

    fn width(&self) -> u32 {
        self.0.borrow().width()
    }

    fn height(&self) -> u32 {
        self.0.borrow().height()
    }

    fn get_next_texture(&mut self) -> Option<Frame> {
        Some(Frame(self.0.borrow().create_view(&Default::default())))
    }

    fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        commands: I,
        _frame: Frame,
    ) -> Option<wgpu::SubmissionIndex> {
        queue.submit(commands)
    }
}
