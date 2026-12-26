//! The graphics device, uploads, and the textures every GPU can take.
use fr_assets::{Error, Format, Image, dds::mip_size};
use glam::Vec3;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use wgpu::util::DeviceExt;

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const SAMPLES: u32 = 4;

/// What to ask of the GPU, from the command line.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Decode BC textures as if the GPU had no support, to test that path on a desktop.
    pub no_bc: bool,
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::Adapter,
    bc: bool,
    /// Bytes handed to textures and buffers so far.
    pub uploaded: AtomicU64,
}

/// wgpu 31 tests indirect command buffers when it opens a Metal device, and Apple's simulator
/// aborts the process for that. Only an instance in strict mode skips the test, but there wgpu
/// refuses the simulator's adapter. So the device alone is opened through a strict instance.
#[cfg(target_abi = "sim")]
fn open_in_simulator(
    adapter: &wgpu::Adapter,
    wanted: &wgpu::DeviceDescriptor,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    use wgpu::hal::{self, Adapter as _, Instance as _};
    let strict = hal::InstanceDescriptor {
        name: "simulator",
        flags: wgpu::InstanceFlags::STRICT_WEBGPU_COMPLIANCE,
        memory_budget_thresholds: Default::default(),
        backend_options: Default::default(),
        telemetry: None,
        display: None,
    };
    // SAFETY: the simulator has one Metal device, so this is the device behind `adapter`, and it
    // is opened with the features and limits that `adapter` reports.
    unsafe {
        let instance = hal::metal::Instance::init(&strict).map_err(|e| e.to_string())?;
        let same = instance.enumerate_adapters(None).into_iter().next().ok_or("no Metal device")?;
        let open = same
            .adapter
            .open(wanted.required_features, &wanted.required_limits, &wanted.memory_hints)
            .map_err(|e| e.to_string())?;
        adapter.create_device_from_hal::<hal::api::Metal>(open, wanted).map_err(|e| e.to_string())
    }
}

/// Whether a device that takes textures up to `side` takes this one. wgpu would panic instead.
fn fits(image: &Image, side: u32) -> Result<(), Error> {
    if image.width.max(image.height) > side { Err(Error::Limit("texture")) } else { Ok(()) }
}

impl Gpu {
    pub fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface>,
        options: Options,
    ) -> Result<Self, String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(|e| format!("no usable graphics device: {e}"))?;
        let bc = adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        // Phones offer less than the WebGPU defaults, so ask for exactly what the adapter has.
        let wanted = wgpu::DeviceDescriptor {
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: adapter.limits(),
            ..Default::default()
        };
        #[cfg(not(target_abi = "sim"))]
        let opened = pollster::block_on(adapter.request_device(&wanted)).map_err(|e| e.to_string());
        #[cfg(target_abi = "sim")]
        let opened = open_in_simulator(&adapter, &wanted);
        let (device, queue) = opened.map_err(|e| format!("cannot open the graphics device: {e}"))?;
        let info = adapter.get_info();
        let bc = bc && !options.no_bc;
        log::info!("{} ({:?}), BC textures: {}", info.name, info.backend, if bc { "native" } else { "decoded" });
        Ok(Self { device, queue, adapter, bc, uploaded: AtomicU64::new(0) })
    }

    pub fn buffer(&self, usage: wgpu::BufferUsages, bytes: &[u8]) -> wgpu::Buffer {
        self.uploaded.fetch_add(bytes.len() as u64, Relaxed);
        // An empty buffer cannot be bound.
        let contents = if bytes.is_empty() { &[0; 4] } else { bytes };
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage })
    }

    /// New texels for a picture made from an [`Image`] of the same size in RGBA8.
    pub fn repaint(&self, picture: &wgpu::TextureView, texels: &[Vec3]) {
        let texture = picture.texture();
        let bytes = |texel: &Vec3| (texel.extend(1.0) * 255.0).round().to_array().map(|part| part as u8);
        let bytes: Vec<u8> = texels.iter().flat_map(bytes).collect();
        if texels.len() as u32 == texture.width() * texture.height() {
            let row = Some(texture.width() * 4);
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: row, rows_per_image: None };
            self.queue.write_texture(texture.as_image_copy(), &bytes, layout, texture.size());
        }
    }

    /// Upload an image with its mip levels. Without BC support it is decoded to RGBA8, four to
    /// eight times the size, so there large textures lose their top level.
    pub fn texture(&self, image: &Image) -> Result<wgpu::TextureView, Error> {
        /// (R) The largest side of a decoded texture.
        const DECODED_SIDE: u32 = 512;
        let whole_blocks = image.width % 4 == 0 && image.height % 4 == 0;
        let mut decoded;
        let image = if image.format == Format::Rgba8 || (self.bc && whole_blocks) {
            image
        } else {
            decoded = image.clone();
            decoded.shrink(DECODED_SIDE);
            decoded = decoded.to_rgba();
            &decoded
        };
        fits(image, self.device.limits().max_texture_dimension_2d)?;
        let format = match image.format {
            Format::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
            Format::Bc2 => wgpu::TextureFormat::Bc2RgbaUnorm,
            Format::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm,
            // The client works in gamma space throughout, and so do we.
            Format::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        };
        let size = |(width, height)| wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let block = format.block_dimensions().0;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: size((image.width, image.height)),
            mip_level_count: image.mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (level, data) in image.mips.iter().enumerate() {
            let (w, h) = mip_size(image.width, image.height, level);
            let row = image.format.size(w.next_multiple_of(block), block) as u32;
            self.uploaded.fetch_add(data.len() as u64, Relaxed);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { mip_level: level as u32, ..texture.as_image_copy() },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
                size((w.next_multiple_of(block), h.next_multiple_of(block))),
            );
        }
        Ok(texture.create_view(&Default::default()))
    }

    /// A texture to draw into.
    pub fn target(&self, format: wgpu::TextureFormat, (width, height): (u32, u32), samples: u32) -> wgpu::Texture {
        // What is multisampled is resolved in its own pass, so on a phone it never leaves the
        // GPU's tile memory.
        let more = match samples {
            1 => wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            _ => wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
        };
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | more,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Copy a rendered RGBA8 or BGRA8 texture back and write it as a PNG.
    pub fn save_png(&self, texture: &wgpu::Texture, path: &std::path::Path) -> Result<(), String> {
        let (width, height) = (texture.width(), texture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        let mapped = buffer.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        let swapped = texture.format() == wgpu::TextureFormat::Bgra8Unorm;
        for line in mapped.chunks_exact(row as usize) {
            for pixel in line[..width as usize * 4].chunks_exact(4) {
                let [a, g, c] = [pixel[0], pixel[1], pixel[2]];
                pixels.extend(if swapped { [c, g, a, 255] } else { [a, g, c, 255] });
            }
        }
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_wider_than_the_device_allows_is_an_error() {
        let (width, height) = (u16::MAX, 1u16);
        let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        tga.extend([width.to_le_bytes(), height.to_le_bytes(), [24, 0]].concat());
        tga.resize(tga.len() + usize::from(width) * 3, 0);
        let image = fr_assets::dds::parse_tga(&tga).unwrap();
        assert_eq!(fits(&image, 16384), Err(Error::Limit("texture")));
        assert_eq!(fits(&image, 65535), Ok(()));
    }
}
