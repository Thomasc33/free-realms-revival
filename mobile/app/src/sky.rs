//! The light of a place at a time of day, from the client's `Resources/SKY/*.xml`, and which of them
//! the ground under the player asks for.
use crate::{gpu::Gpu, library::{Library, guarded}, limits, scene::{Environment, Ring}};
use fr_assets::{
    Format, Result,
    dds::{self, Image},
    reader::Error,
    xml::{self, Tag},
};
use glam::{Vec2, Vec3, Vec4};
use std::{
    collections::HashMap,
    f32::consts::{FRAC_PI_2, PI, TAU},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

/// Where nothing names a sky.
pub const USUAL: &str = "sky_wilds24";
/// (R) About the average of the client's own pictures for the light of a place.
const GREY: Vec3 = Vec3::splat(90.0 / 255.0);
/// The size of every ambient picture in the open world, and the height of the tallest dome there. Of a
/// dome only one column shows.
const AMBIENT: (u32, u32) = (64, 32);
const DOME: (u32, u32) = (1, 256);

/// The attributes of `<element>` in `<section>`: by time what `N` of them and the picture are.
struct Track<const N: usize> {
    keys: Vec<Key<N>>,
}

#[derive(Clone)]
struct Key<const N: usize> {
    hour: f32,
    numbers: [f32; N],
    file: String,
}

fn hours(tag: &Tag) -> f32 {
    let time = tag.get("Time").unwrap_or("0:00");
    let (h, m) = time.split_once(':').unwrap_or((time, "0"));
    h.trim().parse::<f32>().unwrap_or(0.0) + m.trim().parse::<f32>().unwrap_or(0.0) / 60.0
}

impl<const N: usize> Track<N> {
    /// What is not written is as in `usual`.
    fn read(sky: &[Tag], section: &str, element: &str, names: [&str; N], usual: [f32; N]) -> Self {
        let inside = sky.iter().skip_while(|t| t.name != section).skip(1);
        // Only the section's own: the sun's section also holds a lens flare, most often with a brightness of 0.
        let mut depth = 0;
        let own = inside.take_while(|t| t.name.strip_prefix('/') != Some(section)).filter(|t| {
            let own = depth == 0 && t.name == element;
            depth += if t.name.starts_with('/') { -1 } else { i32::from(!t.empty) };
            own
        });
        let number = |tag: &Tag, i: usize| tag.number(names[i]).unwrap_or(usual[i]);
        let mut keys: Vec<_> = own
            .map(|tag| Key {
                hour: hours(tag),
                numbers: std::array::from_fn(|i| number(tag, i)),
                file: tag.get("File").unwrap_or_default().to_lowercase(),
            })
            .collect();
        if keys.is_empty() {
            keys.push(Key { hour: 0.0, numbers: usual, file: String::new() });
        }
        keys.sort_by(|a, b| a.hour.total_cmp(&b.hour));
        Self { keys }
    }

    /// The entries around an hour, and how far it is from the first to the second.
    fn around(&self, hour: f32) -> (&Key<N>, &Key<N>, f32) {
        let next = self.keys.partition_point(|key| key.hour <= hour);
        // Midnight joins the last entry to the first.
        let before = &self.keys[next.checked_sub(1).unwrap_or(self.keys.len() - 1)];
        let after = &self.keys[next % self.keys.len()];
        let span = (after.hour - before.hour).rem_euclid(24.0);
        let t = if span > 0.0 { (hour - before.hour).rem_euclid(24.0) / span } else { 0.0 };
        (before, after, t)
    }

    fn at(&self, hour: f32) -> [f32; N] {
        let (before, after, t) = self.around(hour);
        std::array::from_fn(|i| before.numbers[i] + (after.numbers[i] - before.numbers[i]) * t)
    }
}

/// Where the land starts and ends to fade out. All of it up to the end is loaded, so the end has a
/// limit: that of the farthest place in the game. Only a test and two tools of the client go farther.
fn fade_range(near: f32, far: f32) -> (f32, f32) {
    const FARTHEST: f32 = 1500.0;
    if far <= FARTHEST { (near, far) } else { (near.min(FARTHEST * 0.9), FARTHEST) }
}

/// The texels of a small picture, at the size asked for.
fn small(image: &Image, (width, height): (u32, u32)) -> Vec<Vec3> {
    let image = image.to_rgba();
    let (w, h) = (image.width as usize, image.height as usize);
    let texel = |x: usize, y: usize| {
        let at = (y.min(h - 1) * w + x.min(w - 1)) * 4;
        let part = |i| image.mips.first().and_then(|mip| mip.get(at + i)).map_or(0.0, |&v| f32::from(v) / 255.0);
        Vec3::new(part(0), part(1), part(2))
    };
    let axis = |i: u32, from: usize, to: u32| {
        let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, (from - 1) as f32);
        (at as usize, at.fract())
    };
    (0..width * height)
        .map(|i| {
            let ((x, u), (y, v)) = (axis(i % width, w, width), axis(i / width, h, height));
            texel(x, y).lerp(texel(x + 1, y), u).lerp(texel(x, y + 1).lerp(texel(x + 1, y + 1), u), v)
        })
        .collect()
}

/// What a surface gets from a sky all around it: for each direction the sky's colours weighed by how
/// squarely they fall on a surface that faces there, and added up as light, not as stored colours
/// (client `0080ec60` and `0080d3b0`).
fn gathered(sky: &[Vec3], (width, height): (u32, u32)) -> Vec<Vec3> {
    const GAMMA: f32 = 2.2;
    let (w, h) = (width as usize, height as usize);
    let across: Vec<f32> = (0..w).map(|x| (x as f32 * TAU / w as f32).cos()).collect();
    let up: Vec<(f32, f32)> = (0..h).map(|y| ((y as f32 + 0.5) * PI / h as f32 - FRAC_PI_2).sin_cos()).collect();
    let light: Vec<Vec3> = sky.iter().map(|color| color.powf(GAMMA)).collect();
    (0..w * h)
        .map(|i| {
            let (x, (sin, cos)) = (i % w, up[i / w]);
            let mut sum = Vec3::ZERO;
            for (row, (row_sin, row_cos)) in light.chunks_exact(w).zip(&up) {
                let mut of_row = Vec3::ZERO;
                for (from, color) in row.iter().enumerate() {
                    of_row += *color * (across[x.abs_diff(from)] * cos * row_cos + sin * row_sin).max(0.0);
                }
                sum += of_row * *row_cos;
            }
            (sum * TAU / (w * h) as f32).powf(1.0 / GAMMA)
        })
        .collect()
}

/// The light at one moment, not yet on the graphics card.
struct Light {
    to_sun: Vec3,
    sun_color: Vec3,
    ambient: f32,
    fog_color: Vec3,
    fog_range: Vec4,
    ambient_map: Vec<Vec3>,
    dome_map: Vec<Vec3>,
    /// Each with the share of it that shows.
    rings: Vec<(Ring, f32)>,
}

fn mixed(a: &[Vec3], b: &[Vec3], t: f32) -> Vec<Vec3> {
    a.iter().zip(b).map(|(a, b)| a.lerp(*b, t)).collect()
}

/// A picture at an hour. Where there is none it is `plain` all over.
fn painted<const N: usize>(
    track: &Track<N>,
    pictures: &HashMap<String, Vec<Vec3>>,
    hour: f32,
    size: (u32, u32),
    plain: Vec3,
) -> Vec<Vec3> {
    let (before, after, t) = track.around(hour);
    let even = || vec![plain; (size.0 * size.1) as usize];
    match (pictures.get(&before.file), pictures.get(&after.file)) {
        (Some(a), Some(b)) if before.file != after.file => mixed(a, b, t),
        (Some(a), _) => a.clone(),
        (None, Some(b)) => mixed(&even(), b, t),
        (None, None) => even(),
    }
}

/// Two horizons over each other; the same picture only once.
fn both(a: Vec<(Ring, f32)>, b: Vec<(Ring, f32)>, t: f32) -> Vec<(Ring, f32)> {
    let mut out: Vec<(Ring, f32)> = Vec::new();
    let shares = a.into_iter().map(|(ring, share)| (ring, share * (1.0 - t)));
    for (ring, share) in shares.chain(b.into_iter().map(|(ring, share)| (ring, share * t))) {
        if share <= 0.0 {
            continue;
        }
        match out.iter_mut().find(|(old, _)| Arc::ptr_eq(&old.map, &ring.map)) {
            Some((old, had)) => {
                let t = share / (*had + share);
                (old.color, old.range) = (old.color.lerp(ring.color, t), old.range.lerp(ring.range, t));
                *had += share;
            }
            None => out.push((ring, share)),
        }
    }
    out
}

impl Light {
    fn towards(self, other: Self, t: f32) -> Self {
        Self {
            to_sun: self.to_sun.lerp(other.to_sun, t).try_normalize().unwrap_or(other.to_sun),
            sun_color: self.sun_color.lerp(other.sun_color, t),
            ambient: self.ambient + (other.ambient - self.ambient) * t,
            fog_color: self.fog_color.lerp(other.fog_color, t),
            fog_range: self.fog_range.lerp(other.fog_range, t),
            ambient_map: mixed(&self.ambient_map, &other.ambient_map, t),
            dome_map: mixed(&self.dome_map, &other.dome_map, t),
            rings: both(self.rings, other.rings, t),
        }
    }

    fn put(mut self, gpu: &Gpu, out: &mut Environment) {
        (out.to_sun, out.sun_color, out.ambient) = (self.to_sun, self.sun_color, self.ambient);
        (out.fog_color, out.fog_range) = (self.fog_color, self.fog_range);
        gpu.repaint(&out.ambient_map, &self.ambient_map);
        gpu.repaint(&out.dome_map, &self.dome_map);
        // More than two meet only where the player crosses two borders within seconds.
        self.rings.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.rings.clear();
        out.rings.extend(self.rings.into_iter().take(2).map(|(mut ring, share)| {
            ring.color.w *= share;
            ring
        }));
    }
}

/// One file of `Resources/SKY` with its pictures.
pub struct Sky {
    pub name: String,
    sun: Track<4>,
    direction: Track<2>,
    ambient: Track<1>,
    fog: Track<3>,
    range: Track<2>,
    fade: Track<2>,
    dome: Track<0>,
    ring: Track<6>,
    /// What cannot be read is not here.
    lights: HashMap<String, Vec<Vec3>>,
    domes: HashMap<String, Vec<Vec3>>,
    rings: HashMap<String, Arc<wgpu::TextureView>>,
}

impl Sky {
    /// Some skies of the client name pictures that it does not have. What is missing costs only its own part:
    /// the light is an even grey, the sky has the colour of the fog, the horizon is empty.
    pub fn load(library: &Library, name: &str) -> Result<Self> {
        if !limits::plain(name) {
            return Err(Error::Invalid("sky name"));
        }
        let bytes = library.read_loose(&format!("Resources/SKY/{name}.xml")).unwrap_or_else(|error| {
            library.failed(name, &error);
            Vec::new()
        });
        let text = String::from_utf8_lossy(&bytes);
        let sky: Vec<Tag> = xml::tags(&text).collect();
        let (red, white) = (["R", "G", "B", "Brightness"], [255.0, 255.0, 255.0, 1.0]);
        let mut out = Self {
            name: name.into(),
            sun: Track::read(&sky, "SunLight", "Color", red, white),
            direction: Track::read(&sky, "SunLight", "Direction", ["Heading", "Pitch"], [210.0, 60.0]),
            ambient: Track::read(&sky, "Ambient", "Texture", ["Brightness"], [1.0]),
            fog: Track::read(&sky, "Fog", "Color", ["R", "G", "B"], [255.0; 3]),
            range: Track::read(&sky, "Fog", "Range", ["Near", "Far"], [0.0, 500.0]),
            fade: Track::read(&sky, "Fog", "FadeRange", ["Near", "Far"], [400.0, 448.0]),
            dome: Track::read(&sky, "Dome", "Texture", [], []),
            ring: Track::read(
                &sky,
                "Horizon",
                "Texture",
                ["R", "G", "B", "Opacity", "Bottom", "Top"],
                [255.0, 255.0, 255.0, 1.0, -10.0, 40.0],
            ),
            lights: HashMap::new(),
            domes: HashMap::new(),
            rings: HashMap::new(),
        };
        let failed = |file: &str, error| library.failed(&format!("{name}: {file}"), &error);
        for file in out.ambient.keys.iter().map(|key| &key.file) {
            if !out.lights.contains_key(file) {
                match library.image(file) {
                    Ok(image) => drop(out.lights.insert(file.clone(), gathered(&small(&image, AMBIENT), AMBIENT))),
                    Err(error) => failed(file, error),
                }
            }
        }
        for file in out.dome.keys.iter().map(|key| &key.file) {
            if !out.domes.contains_key(file) {
                match library.image(file) {
                    Ok(image) => drop(out.domes.insert(file.clone(), small(&image, DOME))),
                    Err(error) => failed(file, error),
                }
            }
        }
        for file in out.ring.keys.iter().map(|key| &key.file) {
            if !out.rings.contains_key(file) {
                match library.found(file) {
                    Ok(map) => drop(out.rings.insert(file.clone(), map)),
                    Err(error) => failed(file, error),
                }
            }
        }
        Ok(out)
    }

    fn at(&self, hour: f32) -> Light {
        let [r, g, b, brightness] = self.sun.at(hour);
        // (R) The heading turns from north (x) to east (z).
        let [heading, pitch] = self.direction.at(hour).map(f32::to_radians);
        let fog = Vec3::from(self.fog.at(hour)) / 255.0;
        let ([near, far], [fade_near, fade_far]) = (self.range.at(hour), self.fade.at(hour));
        let fade = fade_range(fade_near, fade_far);
        let (before, after, t) = self.ring.around(hour);
        let ring = |key: &Key<6>| {
            let [r, g, b, opacity, bottom, top] = key.numbers;
            let color = (Vec3::new(r, g, b) / 255.0).extend(opacity);
            let map = self.rings.get(&key.file)?.clone();
            Some((Ring { map, color, range: Vec2::new(bottom, top) }, 1.0))
        };
        Light {
            to_sun: Vec3::new(heading.cos() * pitch.cos(), pitch.sin(), heading.sin() * pitch.cos()),
            sun_color: Vec3::new(r, g, b) / 255.0 * brightness,
            ambient: self.ambient.at(hour)[0],
            fog_color: fog,
            fog_range: Vec4::new(near, far, fade.0, fade.1),
            ambient_map: painted(&self.ambient, &self.lights, hour, AMBIENT, GREY),
            dome_map: painted(&self.dome, &self.domes, hour, DOME, fog.clamp(Vec3::ZERO, Vec3::ONE)),
            rings: both(ring(before).into_iter().collect(), ring(after).into_iter().collect(), t),
        }
    }

    pub fn environment(&self, library: &Library, hour: f32) -> Result<Environment> {
        let gpu = &library.gpu;
        let empty = |(width, height): (u32, u32)| {
            let mips = vec![vec![255; (width * height * 4) as usize]];
            gpu.texture(&Image { format: Format::Rgba8, width, height, mips })
        };
        let glints = library.read_loose("Resources/spec_func.dds").and_then(|bytes| dds::parse_dds(&bytes));
        let glints = glints.unwrap_or_else(|error| {
            library.failed("spec_func.dds", &error);
            Image { format: Format::Rgba8, width: 1, height: 1, mips: vec![vec![0; 4]] }
        });
        let mut out = Environment {
            to_sun: Vec3::Y,
            sun_color: Vec3::ONE,
            ambient: 1.0,
            fog_color: Vec3::ONE,
            fog_range: Vec4::ONE,
            ambient_map: empty(AMBIENT)?,
            dome_map: empty(DOME)?,
            rings: Vec::new(),
            glint_map: gpu.texture(&glints)?,
        };
        self.at(hour).put(gpu, &mut out);
        Ok(out)
    }
}

/// Which sky the ground under the player asks for, and how the client goes from one to the next
/// (client `008ff3d0`): each tile of the land has the number of a row of `ObjectTerrainData.xml`. A new
/// number must stay for a while, so that nobody flickers between two skies along a border.
pub struct Skies {
    rows: HashMap<u32, String>,
    /// From the bottom to the top, each with how far it has covered those below.
    shown: Vec<(Arc<Sky>, f32)>,
    /// The one asked for last.
    wanted: String,
    ground: u32,
    /// Seconds until the ground's sky comes.
    wait: Option<f32>,
    /// The next sky, and how far it covers the others when it is there.
    coming: Option<(Receiver<Result<Sky>>, f32)>,
    /// The player has just been put somewhere: the sky there is there at once.
    arrived: bool,
    /// The hour last put on the graphics card, and seconds since then.
    put: Option<(f32, f32)>,
}

const WAIT_S: f32 = 1.5;
const BLEND_S: f32 = 3.0;
/// (R) The light is mixed anew so often while one sky goes over into another, and else when the day has
/// gone on by so much, which is about a second.
const MIX_S: f32 = 0.05;
const MIX_H: f32 = 0.002;

impl Skies {
    /// `fixed`: this sky everywhere.
    pub fn new(library: &Library, sky: Sky, fixed: bool) -> Self {
        let table = if fixed { Ok(Vec::new()) } else { library.read_loose("Resources/ObjectTerrainData.xml") };
        let table = table.unwrap_or_else(|error| {
            library.failed("ObjectTerrainData.xml", &error);
            Vec::new()
        });
        Self {
            rows: rows(&String::from_utf8_lossy(&table)),
            wanted: sky.name.clone(),
            shown: vec![(Arc::new(sky), 1.0)],
            ground: 0,
            wait: None,
            coming: None,
            arrived: true,
            put: None,
        }
    }

    pub fn arrive(&mut self) {
        self.arrived = true;
    }

    /// The sky that is there or comes.
    pub fn name(&self) -> &str {
        &self.wanted
    }

    /// The sky to load, if any, for the number under the player.
    fn step(&mut self, ground: u32, dt: f32) -> Option<String> {
        if ground != self.ground {
            (self.ground, self.wait) = (ground, Some(WAIT_S));
        }
        let left = self.wait.as_mut()?;
        *left -= dt;
        if *left > 0.0 && !self.arrived {
            return None;
        }
        self.wait = None;
        // Without a row, such as 0 on the sea, the sky stays.
        let name = self.rows.get(&self.ground).filter(|name| **name != self.wanted)?;
        self.wanted.clone_from(name);
        Some(name.clone())
    }

    /// Once a frame. `ground` is the number under the player, if the land there is loaded.
    pub fn update(&mut self, library: &Arc<Library>, ground: Option<u32>, hour: f32, dt: f32, out: &mut Environment) {
        for (_, covered) in &mut self.shown {
            *covered = (*covered + dt / BLEND_S).min(1.0);
        }
        if let Some(top) = self.shown.iter().rposition(|(_, covered)| *covered >= 1.0) {
            // The last mixture still had some of the sky below.
            if top > 0 {
                (self.put, _) = (None, self.shown.drain(..top));
            }
        }
        if let Some(ground) = ground {
            let next = self.step(ground, dt);
            let arrived = std::mem::take(&mut self.arrived);
            if let Some(name) = next {
                let (done, coming) = mpsc::channel();
                let library = library.clone();
                std::thread::spawn(move || done.send(guarded(|| Sky::load(&library, &name))));
                self.coming = Some((coming, if arrived { 1.0 } else { 0.0 }));
            }
        }
        match self.coming.as_ref().map(|(coming, covers)| (coming.try_recv(), *covers)) {
            Some((Ok(sky), covers)) => {
                (self.coming, self.put) = (None, None);
                self.shown.extend(sky.ok().map(|sky| (Arc::new(sky), covers)));
            }
            Some((Err(TryRecvError::Disconnected), _)) => self.coming = None,
            _ => {}
        }
        if let Some((put, since)) = &mut self.put {
            *since += dt;
            if (*put - hour).abs() < MIX_H && (self.shown.len() < 2 || *since < MIX_S) {
                return;
            }
        }
        self.put = Some((hour, 0.0));
        let lights = self.shown.iter().map(|(sky, covered)| (sky.at(hour), *covered));
        if let Some((light, _)) = lights.reduce(|(below, _), (light, covered)| (below.towards(light, covered), 1.0)) {
            light.put(&library.gpu, out);
        }
    }
}

fn rows(text: &str) -> HashMap<u32, String> {
    let row = |tag: Tag| {
        let (id, file) = (tag.get("Id")?.trim().parse().ok()?, tag.get("SkyFileName")?);
        let name = file.strip_suffix(".xml").unwrap_or(file).to_lowercase();
        (limits::plain(&name) && id != 0).then_some((id, name))
    };
    xml::tags(text).filter(|tag| tag.name == "ObjectTerrainData").filter_map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_blend_between_times_and_across_midnight() {
        let text = r#"<Other><Color Time="6:00" R="9"/></Other>
            <Fog><Color Time="22:00" R="100"/><Range Time="0:00" R="7"/>
            <Flare><Color Time="12:00" R="0"/><Shape Time="1:00"/></Flare><Color Time="02:00" R="200"/></Fog>
            <Color Time="6:00" R="9"/>"#;
        let sky: Vec<Tag> = xml::tags(text).collect();
        let red = |section, hour| Track::read(&sky, section, "Color", ["R"], [1.0]).at(hour)[0];
        assert_eq!([2.0, 0.0, 23.0, 12.0].map(|hour| red("Fog", hour)), [200.0, 150.0, 125.0, 150.0]);
        assert_eq!(red("Dome", 1.0), 1.0);
    }

    #[test]
    fn an_even_sky_lights_evenly_and_a_spot_only_its_side() {
        let even = gathered(&[Vec3::splat(0.4); 64 * 32], AMBIENT);
        assert!(even.iter().all(|c| (c.x - 0.4).abs() < 0.002), "{:?} {:?}", even[0], even[64 * 16]);
        let mut spot = vec![Vec3::ZERO; 64 * 32];
        spot[64 * 16 + 10] = Vec3::ONE;
        let lit = gathered(&spot, AMBIENT);
        assert!(lit[64 * 16 + 10].x > lit[64 * 16 + 20].x && lit[64 * 16 + 20].x > 0.0);
        assert_eq!(lit[64 * 16 + 42], Vec3::ZERO, "the far side");
    }

    #[test]
    fn the_land_ends_somewhere() {
        assert_eq!(fade_range(400.0, 448.0), (400.0, 448.0));
        for far in [1e9, f32::INFINITY, f32::NAN] {
            assert_eq!(fade_range(1e8, far), (1350.0, 1500.0));
        }
    }

    #[test]
    fn a_new_region_must_last_before_its_sky_comes() {
        let text = r#"<ObjectTerrainData Id="1" SkyFileName="sky_snowhill24.xml"/>
            <ObjectTerrainData Id="3" SkyFileName="sky_wilds24.xml"/><ObjectTerrainData Id="4" SkyFileName="../x"/>"#;
        let mut skies = Skies {
            rows: rows(text),
            shown: Vec::new(),
            wanted: "sky_wilds24".into(),
            ground: 3,
            wait: None,
            coming: None,
            arrived: false,
            put: None,
        };
        assert_eq!(skies.rows.len(), 2, "a name that is no plain file is no sky");
        let mut walk = |ground, seconds| skies.step(ground, seconds);
        assert_eq!([walk(1, 1.0), walk(3, 1.0), walk(1, 1.0)], [None, None, None], "along the border");
        assert_eq!(walk(1, 1.0).as_deref(), Some("sky_snowhill24"));
        assert_eq!([walk(1, 9.0), walk(0, 9.0)], [None, None], "asked once, and the sea has none");
        assert_eq!(walk(3, 9.0).as_deref(), Some("sky_wilds24"));
    }
}
