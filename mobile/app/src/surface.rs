//! The app on a window's surface, shared by all shells.
use crate::{
    app::{App, Config},
    gpu::{Gpu, Options},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::Arc,
};

/// Called after every update with its seconds, until it says true: a test that plays by itself.
pub type Watch = Box<dyn FnMut(&mut App, f32) -> bool>;

pub struct Shown {
    pub app: App,
    pub instance: wgpu::Instance,
    /// `None` while the system has taken the window away.
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    pub watch: Option<Watch>,
}

pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle())
}

/// The client works in gamma space, so the surface must not convert to sRGB again.
fn plain_format(formats: &[wgpu::TextureFormat]) -> wgpu::TextureFormat {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    let plain = formats.iter().copied().find(|f| matches!(f, Bgra8Unorm | Rgba8Unorm));
    plain.or(formats.first().copied()).unwrap_or(Bgra8Unorm)
}

impl Shown {
    pub fn new(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        (width, height): (u32, u32),
        options: Options,
        config: Config,
    ) -> Result<Self, String> {
        let gpu = Arc::new(Gpu::new(&instance, Some(&surface), options)?);
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        let mut surface_config = surface
            .get_default_config(&gpu.adapter, width.max(1), height.max(1))
            .ok_or("this graphics device cannot draw to the window")?;
        surface_config.format = plain_format(&formats);
        surface.configure(&gpu.device, &surface_config);
        let app = App::new(gpu, surface_config.format, config);
        Ok(Self { app, instance, surface: Some(surface), config: surface_config, watch: None })
    }

    /// The window is gone (`None`) or there is a new one.
    pub fn set_surface(&mut self, surface: Option<wgpu::Surface<'static>>) {
        if let Some(surface) = &surface {
            surface.configure(&self.app.gpu.device, &self.config);
        }
        self.surface = surface;
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32, insets: [f32; 4]) {
        // A minimised window has no size.
        if width == 0 || height == 0 {
            return;
        }
        let limit = self.app.gpu.device.limits().max_texture_dimension_2d;
        (self.config.width, self.config.height) = (width.min(limit), height.min(limit));
        self.app.resize(width, height, scale, insets);
        if let Some(surface) = &self.surface {
            surface.configure(&self.app.gpu.device, &self.config);
        }
    }

    /// Advance and draw. A panic here ends the app; the world's server knows nothing of it, so it can still
    /// save what the player did.
    pub fn frame(&mut self, dt: f32) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| self.advance(dt))) {
            log::error!("the game stopped with a panic; saving the world");
            self.app.last_save();
            resume_unwind(panic);
        }
    }

    fn advance(&mut self, dt: f32) {
        self.app.update(dt);
        self.app.paced(dt);
        if self.watch.as_mut().is_some_and(|watch| watch(&mut self.app, dt)) {
            self.watch = None;
        }
        let Some(surface) = &self.surface else { return };
        use wgpu::CurrentSurfaceTexture as Current;
        let texture = match surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            Current::Outdated | Current::Lost => return surface.configure(&self.app.gpu.device, &self.config),
            _ => return,
        };
        let view = texture.texture.create_view(&Default::default());
        self.app.draw(&view, (self.config.width, self.config.height));
        self.app.gpu.queue.present(texture);
        std::thread::sleep(self.app.braked());
    }
}
