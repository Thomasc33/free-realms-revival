//! Plays a movie from a client folder without a window and saves pictures.
//!
//! `cargo run -p fr-flash --example movie -- <client dir> <movie> <width>x<height> <out dir> [step]...`
//!
//! Steps: `wait=<seconds>`, `shot=<name>`, `tap=<x>,<y>` (in the movie's own units),
//! `call=<path>|<argument>|...` and `set=<path>|<value>`. A number, `true` or `false` is sent as
//! one; anything else is text. Commands from the movie are printed.
use fr_assets::Packs;
use fr_flash::{Bridge, Files, Movie, Rect, Stage, Touch, Value};
use std::{collections::BTreeMap, path::Path, rc::Rc, time::Instant};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const FRAME: f64 = 1.0 / 60.0;

struct Client(Packs);

impl Files for Client {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.0.read(name).ok()
    }
    fn image(&self, address: &str) -> Option<Vec<u8>> {
        println!("  image {address}");
        None
    }
}

#[derive(Default)]
struct Print(BTreeMap<String, usize>);

impl Bridge for Print {
    fn command(&mut self, _movie: &mut Movie, command: &str, argument: &str) {
        let count = self.0.entry(argument.into()).or_default();
        *count += 1;
        if *count <= 3 {
            println!("  {command}: {argument}");
        }
    }
}

fn value(text: &str) -> Value {
    match text {
        "true" => true.into(),
        "false" => false.into(),
        _ => text.parse::<f64>().map_or_else(|_| text.to_string().into(), Into::into),
    }
}

/// The movie over a plain ground, through the same pass the client would use.
fn save(device: &wgpu::Device, queue: &wgpu::Queue, stage: &Stage, movie: &Movie, size: (u32, u32), path: &Path) {
    let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let row = (size.0 * 4).next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * size.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let ground = wgpu::Color { r: 0.24, g: 0.42, b: 0.35, a: 1.0 };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(ground), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        movie.draw(stage, &mut pass, Rect { x: 0.0, y: 0.0, width: size.0 as f32, height: size.1 as f32 });
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        extent,
    );
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("the buffer maps"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("the device answers");
    let mapped = buffer.get_mapped_range(..).expect("the buffer is mapped");
    let pixels: Vec<u8> =
        mapped.chunks_exact(row as usize).flat_map(|line| &line[..size.0 as usize * 4]).copied().collect();
    let file = std::fs::File::create(path).expect("the picture can be written");
    let mut png = png::Encoder::new(file, size.0, size.1);
    png.set_color(png::ColorType::Rgba);
    png.write_header().and_then(|mut w| w.write_image_data(&pixels)).expect("the picture can be written");
    println!("  saved {}", path.display());
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [client, name, size, out, steps @ ..] = &arguments[..] else {
        eprintln!("usage: movie <client dir> <movie> <width>x<height> <out dir> [step]...");
        return;
    };
    let (width, height) = size.split_once('x').expect("the size is <width>x<height>");
    let size: (u32, u32) = (width.parse().expect("a width"), height.parse().expect("a height"));

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("a graphics device");
    let wanted = wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() };
    let (device, queue) = pollster::block_on(adapter.request_device(&wanted)).expect("an open device");

    let start = Instant::now();
    let stage = Stage::new(&instance, &adapter, &device, &queue, FORMAT, 1, None);
    println!("shared set-up: {:.0?}", start.elapsed());
    let files = Rc::new(Client(Packs::open(Path::new(client)).expect("the packs open")));
    let start = Instant::now();
    let mut movie = match Movie::open(&stage, files, name, size) {
        Ok(movie) => movie,
        Err(error) => return println!("FAILED {error}"),
    };
    println!("{name} {:?}: open {:.0?}", movie.size(), start.elapsed());
    let mut bridge = Print::default();
    movie.deliver(&mut bridge);
    let (mut script, mut draw) = (Vec::new(), Vec::new());
    for step in steps {
        let (kind, rest) = step.split_once('=').unwrap_or((step, ""));
        match kind {
            "wait" => {
                for _ in 0..(rest.parse::<f64>().unwrap_or(1.0) / FRAME) as u32 {
                    let start = Instant::now();
                    movie.advance(FRAME, &mut bridge);
                    script.push(start.elapsed().as_secs_f64() * 1000.0);
                    let start = Instant::now();
                    if movie.render() {
                        draw.push(start.elapsed().as_secs_f64() * 1000.0);
                    }
                }
            }
            "shot" => {
                movie.render();
                save(&device, &queue, &stage, &movie, size, &Path::new(out).join(format!("{rest}.png")));
            }
            "tap" => {
                let (x, y) = rest.split_once(',').expect("tap=<x>,<y>");
                let (w, h) = (f64::from(movie.size().0), f64::from(movie.size().1));
                let scale = (f64::from(size.0) / w).min(f64::from(size.1) / h);
                let x = x.parse::<f64>().unwrap_or(0.0) * scale + (f64::from(size.0) - w * scale) / 2.0;
                let y = y.parse::<f64>().unwrap_or(0.0) * scale + (f64::from(size.1) - h * scale) / 2.0;
                let taken = movie.touch(Touch::Down, x, y);
                movie.advance(FRAME, &mut bridge);
                movie.touch(Touch::Up, x, y);
                movie.advance(FRAME, &mut bridge);
                println!("  tap {rest}: {}", if taken { "taken" } else { "passed through" });
            }
            "call" => {
                let mut parts = rest.split('|');
                let path = parts.next().unwrap_or("");
                let result = movie.call(path, &parts.map(value).collect::<Vec<_>>());
                println!("  call {path} -> {result:?}");
                movie.deliver(&mut bridge);
            }
            "set" => {
                let (path, to) = rest.split_once('|').expect("set=<path>|<value>");
                movie.set(path, value(to));
            }
            "get" => println!("  {rest} = {:?}", movie.get(rest)),
            _ => println!("unknown step {step}"),
        }
    }
    for (what, mut times) in [("scripts", script), ("drawing", draw)] {
        times.sort_by(f64::total_cmp);
        if let (Some(median), Some(worst)) = (times.get(times.len() / 2), times.last()) {
            let p99 = times[(times.len() * 99 / 100).min(times.len() - 1)];
            println!("{what}: {} runs, median {median:.2} ms, 99% {p99:.2} ms, worst {worst:.2} ms", times.len());
        }
    }
}
