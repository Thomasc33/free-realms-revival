//! The client's effects. A composite effect (`Resources/ActorCompositeEffectDefinitions.xml`) is a
//! list of parts with their times; a part names a row of an emitter table (particles, lights,
//! sounds and so on); a particle row names a `<ParticleEntity>` file, which holds the emitters.
//!
//! The names and defaults follow the client's own parsers (FreeRealms.exe): entity `0x0086f…`,
//! emitter `0x00875420`, beam `0x00877a00`, instance `0x0086fcf0`, controllers `0x00881…0x0088b…`.
use crate::xml::{self, Tag};
use std::collections::{BTreeMap, HashMap};

/// More than any file of the client has; what comes after is not read.
const MOST: usize = 256;
const MOST_STARTS: usize = 32;
/// A file with more particles than this, over all instances and starts, gets fewer.
const MOST_PARTICLES: usize = 20_000;

/// What a file held that this reader does not know, and how often.
pub type Unread = BTreeMap<String, u32>;

/// The leading number of a text, as C's `atof` takes it: `1.5f` is 1.5.
fn number(text: &str) -> Option<f32> {
    let text = text.trim();
    let end = text.find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).unwrap_or(text.len());
    let mut part = &text[..end];
    while !part.is_empty() {
        if let Ok(value) = part.parse::<f32>() {
            return Some(value).filter(|v| v.is_finite());
        }
        part = &part[..part.len() - 1];
    }
    None
}

/// `1, 2, 3` or `1 2 3`; a missing number keeps `or`'s.
fn vector<const N: usize>(text: &str, or: [f32; N]) -> [f32; N] {
    let mut out = or;
    let mut parts: Box<dyn Iterator<Item = &str>> =
        if text.contains(',') { Box::new(text.split(',')) } else { Box::new(text.split_whitespace()) };
    for slot in &mut out {
        if let Some(value) = parts.next().and_then(number) {
            *slot = value;
        }
    }
    out
}

fn yes(text: &str) -> bool {
    ["true", "yes", "1"].iter().any(|word| text.trim().eq_ignore_ascii_case(word))
}

fn get<const N: usize>(tag: &Tag, name: &str, or: [f32; N]) -> [f32; N] {
    tag.get(name).map_or(or, |text| vector(text, or))
}

fn one(tag: &Tag, name: &str, or: f32) -> f32 {
    tag.get(name).and_then(number).unwrap_or(or)
}

fn flag(tag: &Tag, name: &str) -> bool {
    tag.get(name).is_some_and(yes)
}

/// A curve over a particle's life through `start`, `mid` at half time and `end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve<const N: usize> {
    pub start: [f32; N],
    pub mid: Option<[f32; N]>,
    pub end: [f32; N],
    pub tightness: f32,
    /// The part of the life the curve runs over.
    pub domain: [f32; 2],
}

impl<const N: usize> Curve<N> {
    fn flat(value: f32) -> Self {
        Self { start: [value; N], mid: None, end: [value; N], tightness: 1.0, domain: [0.0, 1.0] }
    }

    /// Client `0x008830b0` (one number) and `0x00886010` (four).
    pub fn at(&self, age: f32) -> [f32; N] {
        let [low, high] = self.domain;
        let span = high - low;
        let t = if span.abs() < 1e-6 {
            f32::from(u8::from(age >= low))
        } else {
            ((age - low) / span).clamp(0.0, 1.0)
        };
        std::array::from_fn(|i| {
            let (s, e) = (self.start[i], self.end[i]);
            let Some(mid) = self.mid else { return s + (e - s) * t };
            let (m, d) = (mid[i], self.tightness * (e - s));
            let (c1, c2) = (-5.0 * s + 4.0 * m + e - 2.0 * d, 8.0 * s - 4.0 * (m + e) + 6.0 * d);
            s + t * (c1 + t * (c2 + t * 4.0 * (e - s - d)))
        })
    }
}

/// Where particles are born. The shapes stand on +Z, the way the client builds them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A disc in XY, `height` deep. Particles leave at `launch` radians from +Z, outwards.
    Circle { radius: f32, inner: f32, height: f32, launch: f32, steps: Option<u32> },
    Sphere { radius: f32, inner: f32 },
    Line { start: [f32; 3], end: [f32; 3], steps: Option<u32> },
    Box { min: [f32; 3], max: [f32; 3] },
    /// Along the bones of the actor that carries the effect.
    Skeleton,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Controller {
    PositionFromShape { offset: f32 },
    VelocityFromShape { bias: [f32; 3], speed: [f32; 2] },
    RandomVelocity { bias: [f32; 3], speed: [f32; 2] },
    ConstantVelocity([f32; 3]),
    ApplyVelocity,
    Acceleration([f32; 3]),
    OffsetCurve(Curve<3>),
    /// Amplitude over the life, then degrees a second and the phase of each axis in degrees.
    OffsetWave { amplitude: Curve<3>, frequency: [f32; 2], phase: Phase },
    Orbit { axis: [f32; 3], alignment: f32, radius: [f32; 2], frequency: [f32; 2], circularity: [f32; 2] },
    /// Degrees; so are the two below.
    Angle([f32; 2]),
    Spin { range: [f32; 2], bipolar: bool },
    Size([f32; 2]),
    ScaleCurve(Curve<1>),
    Frame([f32; 2]),
    /// Frames with their weights.
    FrameChoice(Vec<[f32; 2]>),
    FrameSequence { curve: [f32; 2], seconds: Option<f32>, clamp: [f32; 2] },
    Color([[f32; 4]; 2]),
    ColorCurve { curve: Curve<4>, before_hsv: bool },
    /// The colour so far is hue in degrees, saturation and value.
    Hsv,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Offset([f32; 3]),
    Random([f32; 2]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Blend {
    /// Lets the light behind through where it is not covered.
    #[default]
    Blend,
    /// Adds light.
    Screen,
    /// Takes light away.
    Multiply,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    pub texture: Option<String>,
    pub mask: Option<String>,
    pub blend: Blend,
    /// Lit by the sun and the sky (`LitSpriteParticle`).
    pub lit: bool,
    pub softness: f32,
    pub depth_bias: f32,
    pub frames: u32,
    pub scroll: f32,
    pub tiling: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Facing {
    Camera,
    /// Turns to the camera about its upright only.
    Upright,
    Fixed([f32; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beam {
    pub segments: u32,
    /// How much of a life the ribbon trails behind its head.
    pub length: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub name: String,
    pub beam: Option<Beam>,
    /// Particles alive at once.
    pub count: u32,
    /// The share of a life over which `count` particles are born.
    pub spread: f32,
    pub continuous: bool,
    pub facing: Facing,
    pub shape: Shape,
    pub life: [f32; 2],
    pub material: Material,
    /// In the file's order, which matters for colours.
    pub controllers: Vec<Controller>,
}

/// What a particle's coordinates move with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// Nothing: it stays where it was born.
    World,
    /// The whole effect.
    Entity,
    /// The emitter, its spin included.
    Emitter,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// Index into [`Particles::emitters`].
    pub emitter: usize,
    pub space: Space,
    pub trail: Space,
    pub offset: [f32; 3],
    /// Where the emitter's +Z points.
    pub direction: Option<[f32; 3]>,
    /// Axis and degrees.
    pub rotation: Option<[f32; 4]>,
    pub scale: [f32; 3],
    /// Axis and degrees a second.
    pub spin: Option<[f32; 4]>,
    /// The emitter's clock gains `hurry` x lives for each metre it moves (client `0x0086bd50`).
    pub hurry: f32,
    /// Seconds, in order.
    pub starts: Vec<f32>,
    pub stops: Vec<f32>,
}

/// One `<ParticleEntity>` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Particles {
    pub radius: f32,
    pub continuous: bool,
    pub end: f32,
    pub emitters: Vec<Emitter>,
    pub instances: Vec<Instance>,
}

fn shape(tag: &Tag, count: u32) -> Option<Shape> {
    let steps = flag(tag, "RegularSpacing").then(|| match one(tag, "SpacingSteps", 0.0) as u32 {
        0 => count.max(1),
        steps => steps,
    });
    let radius = one(tag, "Radius", 1.0).max(0.0);
    let rim = flag(tag, "Perimeter") || flag(tag, "Surface");
    let inner = if rim { radius } else { one(tag, "InnerRadius", 0.0).clamp(0.0, radius) };
    let launch = one(tag, "LaunchAngle", 0.0).to_radians();
    Some(match &*tag.get("Type")?.trim().to_ascii_lowercase() {
        "circle" => Shape::Circle { radius, inner, height: one(tag, "Height", 0.0), launch, steps },
        "cylinder" => Shape::Circle { radius, inner, height: one(tag, "Height", 1.0), launch, steps },
        "sphere" => Shape::Sphere { radius, inner },
        "line" => {
            Shape::Line { start: get(tag, "Start", [0.0; 3]), end: get(tag, "End", [0.0; 3]), steps }
        }
        "box" => Shape::Box { min: get(tag, "Min", [0.0; 3]), max: get(tag, "Max", [0.0; 3]) },
        "skeleton" => Shape::Skeleton,
        _ => return None,
    })
}

fn range(tag: &Tag, or: f32) -> [f32; 2] {
    let min = one(tag, "Min", or);
    [min, one(tag, "Max", min)]
}

fn controller(tag: &Tag) -> Option<Controller> {
    use Controller::*;
    let bias = || get(tag, "Bias", [0.0; 3]);
    Some(match &*tag.get("Type")?.trim().to_ascii_lowercase() {
        "positionfromshape" => PositionFromShape { offset: one(tag, "Offset", 0.0) },
        "velocityfromshape" => VelocityFromShape { bias: bias(), speed: [1.0; 2] },
        "randomvelocity" => RandomVelocity { bias: bias(), speed: [1.0; 2] },
        "constantvelocity" => ConstantVelocity(get(tag, "Velocity", [0.0; 3])),
        "applyvelocity" => ApplyVelocity,
        "applyconstantacceleration" => Acceleration(get(tag, "Acceleration", [0.0; 3])),
        "offsetcurve" => OffsetCurve(Curve::flat(0.0)),
        "offsetwave" => {
            let phase = Phase::Offset([0.0; 3]);
            OffsetWave { amplitude: Curve::flat(0.0), frequency: [360.0; 2], phase }
        }
        "orbit" => Orbit {
            axis: get(tag, "Axis", [0.0, 0.0, 1.0]),
            alignment: one(tag, "Alignment", 1.0).clamp(0.0, 1.0),
            radius: [0.0; 2],
            frequency: [360.0; 2],
            circularity: [1.0; 2],
        },
        "anglerange" => Angle(range(tag, 0.0)),
        "constantangle" => Angle([one(tag, "Angle", 0.0); 2]),
        "spinrange" => Spin { range: range(tag, 0.0), bipolar: flag(tag, "Bipolar") },
        "sizerange" => Size(range(tag, 1.0)),
        "constantsize" => Size([one(tag, "Size", 1.0); 2]),
        "scalecurve" => ScaleCurve(Curve::flat(1.0)),
        "constantframe" => Frame([one(tag, "Frame", 0.0); 2]),
        "randomframe" => Frame(range(tag, 0.0)),
        "framesequence" => FrameSequence { curve: [0.0; 2], seconds: None, clamp: [f32::MIN, f32::MAX] },
        "constantcolor" => Color([get(tag, "Color", [1.0; 4]); 2]),
        "colorrange" => {
            let min = get(tag, "Min", [1.0; 4]);
            Color([min, get(tag, "Max", min)])
        }
        "colorcurve" => ColorCurve { curve: Curve::flat(1.0), before_hsv: flag(tag, "PreHSV") },
        "hsvcolor" => Hsv,
        _ => return None,
    })
}

fn fill<const N: usize>(curve: &mut Curve<N>, tag: &Tag) {
    curve.start = get(tag, "Start", curve.start);
    curve.end = get(tag, "End", curve.start);
    curve.mid = tag.get("Mid").map(|text| vector(text, curve.start));
    curve.tightness = one(tag, "Tightness", 1.0);
}

/// An element inside a controller. False when the controller has no use for it.
fn detail(controller: &mut Controller, tag: &Tag) -> bool {
    use Controller::*;
    match (tag.name, controller) {
        ("Curve", OffsetCurve(curve)) => fill(curve, tag),
        ("Curve", ScaleCurve(curve)) => fill(curve, tag),
        ("Curve", ColorCurve { curve, .. }) => fill(curve, tag),
        ("Amplitude", OffsetWave { amplitude, .. }) => fill(amplitude, tag),
        ("Domain", OffsetCurve(Curve { domain, .. }) | ScaleCurve(Curve { domain, .. })) => {
            *domain = [one(tag, "Min", 0.0), one(tag, "Max", 1.0)];
        }
        ("Domain", ColorCurve { curve, .. }) => {
            curve.domain = [one(tag, "Min", 0.0), one(tag, "Max", 1.0)];
        }
        ("SpeedRange", VelocityFromShape { speed, .. } | RandomVelocity { speed, .. }) => {
            *speed = range(tag, 1.0);
        }
        ("Frequency", OffsetWave { frequency, .. } | Orbit { frequency, .. }) => {
            *frequency = range(tag, 360.0);
        }
        ("Phase", OffsetWave { phase, .. }) => {
            *phase = match tag.get("Offset") {
                Some(text) => Phase::Offset(vector(text, [0.0; 3])),
                None => Phase::Random(range(tag, 0.0)),
            };
        }
        ("Radius", Orbit { radius, .. }) => *radius = range(tag, 0.0),
        ("Circularity", Orbit { circularity, .. }) => *circularity = range(tag, 1.0),
        ("Sequence", FrameSequence { curve, seconds, .. }) => {
            *curve = [one(tag, "Start", 0.0), one(tag, "End", 0.0)];
            *seconds = tag.get("Duration").and_then(number).filter(|s| *s > 0.0);
        }
        ("Clamp", FrameSequence { clamp, .. }) => {
            *clamp = [one(tag, "Min", f32::MIN), one(tag, "Max", f32::MAX)];
        }
        ("Probability", choice @ (Frame(_) | FrameChoice(_))) => {
            let row = [one(tag, "Frame", 0.0), one(tag, "Weight", 1.0).max(0.0)];
            match choice {
                FrameChoice(rows) if rows.len() < MOST => rows.push(row),
                FrameChoice(_) => {}
                other => *other = FrameChoice(vec![row]),
            }
        }
        _ => return false,
    }
    true
}

fn parameter(material: &mut Material, tag: &Tag) -> bool {
    let file = || tag.get("File").map(|name| name.trim().to_lowercase()).filter(|name| !name.is_empty());
    let value = |or| one(tag, "Value", or);
    match tag.get("Name").unwrap_or_default().trim() {
        "ColorTexture" => material.texture = file(),
        "MaskTexture" => material.mask = file(),
        "BlendMode" => {
            material.blend = match &*tag.get("BlendMode").unwrap_or_default().trim().to_ascii_lowercase() {
                "blend" => Blend::Blend,
                "screen" => Blend::Screen,
                "multiply" => Blend::Multiply,
                _ => return false,
            }
        }
        "Softness" => material.softness = value(1.0).max(0.0),
        "DepthBias" => material.depth_bias = value(0.0),
        "FrameCount" => material.frames = value(1.0).clamp(1.0, 1024.0) as u32,
        "Scroll" => material.scroll = value(0.0),
        "Tiling" => material.tiling = value(1.0),
        _ => return false,
    }
    true
}

fn emitter(tag: &Tag) -> Emitter {
    let facing = match (tag.get("FacingDirection"), tag.get("FaceCamera")) {
        (Some(way), _) => Facing::Fixed(vector(way, [0.0; 3])),
        (_, Some(way)) if way.trim().eq_ignore_ascii_case("lollipop") => Facing::Upright,
        (_, Some(way)) if !yes(way) => Facing::Fixed([0.0, 0.0, 1.0]),
        _ => Facing::Camera,
    };
    Emitter {
        name: tag.get("Name").unwrap_or_default().trim().into(),
        beam: (tag.name == "BeamEmitter").then(|| Beam {
            segments: one(tag, "Segments", 1.0).clamp(1.0, 256.0) as u32,
            length: one(tag, "Length", 1.0).clamp(0.001, 100.0),
        }),
        count: one(tag, "Count", 1.0).clamp(0.0, 100_000.0) as u32,
        spread: one(tag, "TimeDistribution", 1.0).clamp(0.001, 1.0),
        continuous: flag(tag, "Continuous"),
        facing,
        shape: Shape::Sphere { radius: 0.0, inner: 0.0 },
        life: [1.0; 2],
        material: Material { softness: 1.0, frames: 1, tiling: 1.0, ..Material::default() },
        controllers: Vec::new(),
    }
}

fn space(text: Option<&str>) -> Option<Space> {
    match &*text?.trim().to_ascii_lowercase() {
        "world" => Some(Space::World),
        "entity" => Some(Space::Entity),
        "emitter" => Some(Space::Emitter),
        _ => None,
    }
}

fn instance(tag: &Tag) -> Instance {
    let at = space(tag.get("ParticleCoordinates")).unwrap_or(Space::World);
    let place = ["Position", "Location", "Offset"].iter().find_map(|name| tag.get(name));
    let turn = tag.get("Orientation").or(tag.get("Rotation"));
    Instance {
        emitter: usize::MAX,
        space: at,
        trail: space(tag.get("TrailCoordinates")).unwrap_or(at),
        offset: place.map_or([0.0; 3], |text| vector(text, [0.0; 3])),
        direction: tag.get("Direction").map(|text| vector(text, [0.0; 3])).filter(|d| *d != [0.0; 3]),
        rotation: turn.map(|text| vector(text, [0.0; 4])),
        scale: get(tag, "Scale", [1.0; 3]),
        spin: tag.get("Spin").map(|text| vector(text, [0.0; 4])).filter(|s| s[3] != 0.0),
        hurry: one(tag, "TimeDilation", 0.0).max(0.0),
        starts: Vec::new(),
        stops: Vec::new(),
    }
}

/// Whether a text is a particle file at all: the packs hold many other `.xml` files.
pub fn is_particles(text: &str) -> bool {
    text.contains("<ParticleEntity")
}

/// Reads one `<ParticleEntity>` file. What it does not know goes to `unread`.
pub fn parse_particles(text: &str, unread: &mut Unread) -> Option<Particles> {
    let mut out = Particles::default();
    let mut found = false;
    // The controller being filled, None while an unknown one is open.
    let mut in_controller = false;
    let mut in_emitter = false;
    let mut names: Vec<String> = Vec::new();
    for tag in xml::tags(text) {
        let mut miss = |what: String| *unread.entry(what).or_default() += 1;
        match tag.name {
            "ParticleEntity" => {
                found = true;
                out.radius = one(&tag, "BoundingRadius", 1.0).max(one(&tag, "MinimumRadius", 0.0));
                out.continuous = flag(&tag, "Continuous");
                out.end = one(&tag, "EndTime", 1.0).max(0.0);
            }
            "SpriteEmitter" | "BeamEmitter" if out.emitters.len() < MOST => {
                in_emitter = !tag.empty;
                out.emitters.push(emitter(&tag));
            }
            "/SpriteEmitter" | "/BeamEmitter" => (in_emitter, in_controller) = (false, false),
            "Instance" if out.instances.len() < MOST => {
                names.push(tag.get("Emitter").unwrap_or_default().trim().into());
                out.instances.push(instance(&tag));
            }
            "StartEmission" | "StopEmission" => {
                let time = one(&tag, "Time", 0.0).max(0.0);
                if let Some(instance) = out.instances.last_mut() {
                    let list = if tag.name == "StartEmission" { &mut instance.starts } else { &mut instance.stops };
                    if list.len() < MOST_STARTS {
                        list.push(time);
                    }
                }
            }
            "/Controller" => in_controller = false,
            name if name.starts_with('/') => {}
            name => {
                let Some(emitter) = out.emitters.last_mut().filter(|_| in_emitter) else {
                    miss(name.into());
                    continue;
                };
                let known = match name {
                    "Shape" => shape(&tag, emitter.count).map(|shape| emitter.shape = shape).is_some(),
                    "LifetimeRange" => {
                        emitter.life = range(&tag, 1.0).map(|life| life.clamp(1e-3, 1e6));
                        true
                    }
                    "Material" => {
                        emitter.material.lit = tag.get("Name").is_some_and(|n| n.trim() == "LitSpriteParticle");
                        true
                    }
                    "Parameter" => parameter(&mut emitter.material, &tag),
                    "Controller" => {
                        let new = controller(&tag).filter(|_| emitter.controllers.len() < MOST);
                        in_controller = new.is_some() && !tag.empty;
                        let known = new.is_some();
                        emitter.controllers.extend(new);
                        known
                    }
                    _ if in_controller => {
                        emitter.controllers.last_mut().is_some_and(|controller| detail(controller, &tag))
                    }
                    _ => false,
                };
                if !known {
                    let which = tag.get("Type").or(tag.get("Name")).unwrap_or_default();
                    miss(format!("{name} {which}").trim_end().into());
                }
            }
        }
    }
    for (instance, name) in out.instances.iter_mut().zip(&names) {
        instance.emitter = out.emitters.iter().position(|e| e.name == *name).unwrap_or(usize::MAX);
        instance.starts.sort_by(f32::total_cmp);
        instance.stops.sort_by(f32::total_cmp);
        if instance.emitter == usize::MAX {
            *unread.entry("Instance of an emitter that is not there".into()).or_default() += 1;
        }
    }
    out.instances.retain(|instance| instance.emitter != usize::MAX);
    // The client's clock of a file (`0x00872940`) holds its starts, its stops and the end. A continuous
    // file puts each back one `EndTime` later, if there is one (`0x00872900`). Any other stops when
    // none is left (`0x0086bfa9`): at the last of them, not at `EndTime`.
    // (R) No real file turns faster than a hundredth of a second.
    out.continuous &= out.end >= 0.01;
    if !out.continuous {
        out.end = out.instances.iter().flat_map(|i| i.starts.iter().chain(&i.stops)).copied().fold(out.end, f32::max);
    }
    let count = |i: &Instance| out.emitters[i.emitter].count as usize * i.starts.len().max(1);
    let all: usize = out.instances.iter().map(count).sum();
    if all > MOST_PARTICLES {
        let fewer = |count: u32| (count as usize * MOST_PARTICLES).div_ceil(all) as u32;
        out.emitters.iter_mut().for_each(|emitter| emitter.count = fewer(emitter.count));
    }
    found.then_some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Particle,
    Mesh,
    Light,
    Sound,
    Camera,
    Rumble,
    /// Tints the whole model.
    Material,
}

impl Kind {
    pub const ALL: [Kind; 7] = {
        use Kind::*;
        [Particle, Mesh, Light, Sound, Camera, Rumble, Material]
    };

    /// The pack file with this kind's rows.
    pub fn table(self) -> &'static str {
        match self {
            Kind::Particle => "actorparticleemitterdefinitions.xml",
            Kind::Mesh => "actormeshemitterdefinitions.xml",
            Kind::Light => "actorlightemitterdefinitions.xml",
            Kind::Sound => "actorsoundemitterdefinitions.xml",
            Kind::Camera => "actorcameraeffectdefinitions.xml",
            Kind::Rumble => "actorrumbleeffectdefinitions.xml",
            Kind::Material => "actormodelmaterialdefinitions.xml",
        }
    }

    fn read(text: &str) -> Option<Self> {
        Some(match text.trim() {
            "PARTICLE" => Kind::Particle,
            "MESH" => Kind::Mesh,
            "LIGHT" => Kind::Light,
            "SOUND" => Kind::Sound,
            "CAMERA" => Kind::Camera,
            "RUMBLE" => Kind::Rumble,
            "MODELMATERIAL" => Kind::Material,
            _ => return None,
        })
    }
}

/// One part of a composite effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub kind: Kind,
    /// Row of [`Kind::table`].
    pub id: i32,
    /// The animation event that sets the part off, if one does.
    pub trigger: Option<String>,
    pub starts: Vec<f32>,
    pub stops: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Composite {
    pub id: i32,
    pub name: String,
    /// Seconds until the whole effect ends by itself, when nobody asks for another time.
    pub life: Option<f32>,
    /// It never ends before this (client `0x00969a56`).
    pub least: f32,
    pub parts: Vec<Part>,
    /// Hours between which it shows.
    pub hours: Option<[f32; 2]>,
}

/// Where the effects of one kind of thing are defined: a row of an emitter table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub name: String,
    pub bone: Option<String>,
    pub scale: f32,
    pub offset: [f32; 3],
    /// Heading and pitch in radians.
    pub turn: [f32; 2],
    /// Keeps upright however the bone turns.
    pub world: bool,
    /// The particle file or the actor.
    pub file: String,
    pub color: [f32; 4],
    /// Strength of a light, an earthquake or a rumble.
    pub intensity: f32,
    pub radius: f32,
    pub falloff: f32,
    /// 0 for until it is stopped.
    pub seconds: f32,
    pub ease: [f32; 2],
}

pub fn parse_composites(text: &str, unread: &mut Unread) -> HashMap<i32, Composite> {
    let mut out: Vec<Composite> = Vec::new();
    let mut open = false;
    for tag in xml::tags(text) {
        let mut miss = |what: String| *unread.entry(what).or_default() += 1;
        match tag.name {
            "EffectDefinition" => out.push(Composite {
                id: one(&tag, "id", 0.0) as i32,
                name: tag.get("name").unwrap_or_default().into(),
                life: tag.get("defaultLifeTime").and_then(number).filter(|s| *s > 0.0),
                least: one(&tag, "minLifeTime", 0.0).max(0.0),
                parts: Vec::new(),
                hours: tag.get("startTimeOfDay").and_then(number).zip(tag.get("stopTimeOfDay").and_then(number)).map(Into::into),
            }),
            "Effect" => {
                let kind = tag.get("effectType").unwrap_or_default();
                let part = Kind::read(kind).zip(tag.get("effectId").and_then(number)).map(|(kind, id)| Part {
                    kind,
                    id: id as i32,
                    trigger: tag.get("triggerName").filter(|name| !name.is_empty()).map(Into::into),
                    starts: Vec::new(),
                    stops: Vec::new(),
                });
                let composite = out.last_mut().filter(|c| c.parts.len() < MOST);
                open = part.is_some() && composite.is_some();
                match part {
                    Some(part) => composite.into_iter().for_each(|c| c.parts.push(part.clone())),
                    None => miss(format!("Effect {kind}")),
                }
            }
            "Trigger" if open => {
                let time = one(&tag, "time", 0.0).max(0.0);
                let Some(part) = out.last_mut().and_then(|c| c.parts.last_mut()) else { continue };
                match tag.get("eventSlot") {
                    Some("0") if part.starts.len() < MOST => part.starts.push(time),
                    // 1 stops it, 2 ends it.
                    Some("1" | "2") if part.stops.len() < MOST => part.stops.push(time),
                    slot => miss(format!("Trigger slot {}", slot.unwrap_or_default())),
                }
            }
            "Definitions" => {}
            name if name.starts_with('/') => {}
            name => miss(name.into()),
        }
    }
    out.into_iter().map(|composite| (composite.id, composite)).collect()
}

/// The rows of any emitter table.
pub fn parse_rows(text: &str) -> HashMap<i32, Row> {
    let rows = xml::tags(text).filter(|tag| tag.name == "EffectDefinition").filter_map(|tag| {
        let id = tag.get("id").and_then(number)? as i32;
        let of = |name| one(&tag, name, 0.0);
        Some((
            id,
            Row {
                name: tag.get("name").unwrap_or_default().into(),
                bone: tag.get("boneName").filter(|name| !name.is_empty()).map(Into::into),
                scale: one(&tag, "scale", 1.0),
                offset: ["offsetX", "offsetY", "offsetZ"].map(of),
                turn: ["heading", "pitch"].map(of),
                world: flag(&tag, "worldOrientation"),
                file: tag.get("definitionName").or(tag.get("actorDefinition")).unwrap_or_default().to_lowercase(),
                color: get(&tag, "color", [1.0; 4]),
                intensity: one(&tag, "intensity", one(&tag, "intensity1", 1.0)),
                radius: of("radius"),
                falloff: of("falloff"),
                seconds: of("duration"),
                ease: ["easeInTime", "easeOutTime"].map(of),
            },
        ))
    });
    rows.collect()
}

/// A named place on a model: a joint, moved by an offset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Socket {
    /// None on a model without a skeleton.
    pub joint: Option<String>,
    /// Heading, pitch and roll in degrees.
    pub turn: [f32; 3],
    pub offset: [f32; 3],
    pub scale: [f32; 3],
}

/// `Resources/ActorSockets.xml`: by skeleton or model name, then by socket name, in lower case.
pub fn parse_sockets(text: &str) -> HashMap<String, HashMap<String, Socket>> {
    let mut names: HashMap<&str, String> = HashMap::new();
    let mut out: HashMap<String, HashMap<String, Socket>> = HashMap::new();
    let (mut body, mut socket) = (String::new(), String::new());
    for tag in xml::tags(text) {
        match tag.name {
            "Socket" => {
                if let (Some(id), Some(name)) = (tag.get("id"), tag.get("name")) {
                    names.insert(id, name.to_lowercase());
                }
            }
            "Model" | "Skeleton" => body = tag.get("name").unwrap_or_default().to_lowercase(),
            "BoneSocket" => {
                socket = tag.get("id").and_then(|id| names.get(id)).cloned().unwrap_or_default();
                let joint = tag.get("bone").map(str::to_lowercase);
                let place = Socket { joint, scale: [1.0; 3], ..Socket::default() };
                out.entry(body.clone()).or_default().insert(socket.clone(), place);
            }
            "HprOffset" => {
                if let Some(place) = out.get_mut(&body).and_then(|sockets| sockets.get_mut(&socket)) {
                    place.turn = ["heading", "pitch", "roll"].map(|name| one(&tag, name, 0.0));
                    place.offset = ["offsetX", "offsetY", "offsetZ"].map(|name| one(&tag, name, 0.0));
                    place.scale = ["scaleX", "scaleY", "scaleZ"].map(|name| one(&tag, name, 1.0));
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"<?xml version="1.0"?><!------ glow ------>
        <ParticleEntity BoundingRadius="3" Continuous="yes" EndTime="2.5">
          <SpriteEmitter Name="glow" Count="4" TimeDistribution="0" Continuous="True" FaceCamera="Lollipop">
            <Shape Type="circle" Radius="2 "Perimeter="true" LaunchAngle = "-90" RegularSpacing="true"/>
            <LifetimeRange Min="1" Max="2f" />
            <Material Name="SpriteParticle">
              <Parameter Name="ColorTexture" File="Glow.dds" />
              <Parameter Name="BlendMode" BlendMode="Screen" />
              <Parameter Name="Odd" Value="1" />
            </Material>
            <Controller Type="VelocityfromShape" Bias="0,,2"><SpeedRange Min=".5" Max="1"/></Controller>
            <Controller Type="ScaleCurve"><Curve Start="0" Mid="1" End="0"/><Domain Min="0" Max=".5"/></Controller>
            <Controller Type="Teleport"><Curve Start="9" End="9"/></Controller>
          </SpriteEmitter>
          <Instance Emitter="glow" ParticleCoordinates="emitter" Location="0, 1, 0" TimeDilation=".2">
            <StopEmission Time="2"/><StartEmission Time="1"/>
          </Instance>
          <Instance Emitter="gone"/>
        </ParticleEntity>"#;

    #[test]
    fn a_particle_file_reads_and_the_unknown_is_counted() {
        let mut unread = Unread::new();
        let file = parse_particles(FILE, &mut unread).unwrap();
        let glow = &file.emitters[0];
        assert!(file.continuous && glow.continuous);
        assert_eq!((file.end, glow.count, glow.spread, glow.facing), (2.5, 4, 0.001, Facing::Upright));
        let launch = -std::f32::consts::FRAC_PI_2;
        assert_eq!(glow.shape, Shape::Circle { radius: 2.0, inner: 2.0, height: 0.0, launch, steps: Some(4) });
        assert_eq!((glow.life, glow.material.blend), ([1.0, 2.0], Blend::Screen));
        assert_eq!(glow.material.texture.as_deref(), Some("glow.dds"));
        assert_eq!(glow.controllers[0], Controller::VelocityFromShape { bias: [0.0, 0.0, 2.0], speed: [0.5, 1.0] });
        let Controller::ScaleCurve(curve) = &glow.controllers[1] else { panic!("{:?}", glow.controllers) };
        assert_eq!([0.0, 0.25, 0.5, 1.0].map(|age| curve.at(age)[0]), [0.0, 1.0, 0.0, 0.0]);
        let stand = &file.instances[0];
        assert_eq!((file.instances.len(), stand.space, stand.offset), (1, Space::Emitter, [0.0, 1.0, 0.0]));
        assert_eq!((&stand.starts[..], &stand.stops[..]), (&[1.0][..], &[2.0][..]));
        let names: Vec<&str> = unread.keys().map(String::as_str).collect();
        let gone = "Instance of an emitter that is not there";
        assert_eq!(names, ["Controller Teleport", "Curve", gone, "Parameter Odd"]);
    }

    #[test]
    fn damage_never_panics() {
        for end in (0..FILE.len()).filter(|end| FILE.is_char_boundary(*end)) {
            parse_particles(&FILE[..end], &mut Unread::new());
        }
        let wild = r#"<ParticleEntity EndTime="nan"><Curve/><SpriteEmitter Count="-5" Name="a"><Shape/>
            <LifetimeRange Min="1e40"/><Controller/><Probability/></SpriteEmitter><Instance Emitter="a"/>"#;
        let file = parse_particles(wild, &mut Unread::new()).unwrap();
        assert_eq!((file.end, file.emitters[0].count, file.emitters[0].life), (1.0, 0, [1.0; 2]));
        let many = r#"<ParticleEntity><SpriteEmitter Count="100000" Name="a"/>"#.to_owned();
        let file = parse_particles(&(many + &r#"<Instance Emitter="a"/>"#.repeat(200)), &mut Unread::new()).unwrap();
        assert_eq!((file.instances.len(), file.emitters[0].count), (200, 100));
    }

    #[test]
    fn composites_and_rows_read() {
        let text = r#"<Definitions><EffectDefinition name="hit" id="7" defaultLifeTime="2">
            <Effect triggerName="ap_contact" effectType="PARTICLE" effectId="3">
              <Trigger time="0.2" eventSlot="0"/><Trigger time="0.6" eventSlot="1"/></Effect>
            <Effect effectType="SMELL" effectId="1"><Trigger time="1" eventSlot="0"/></Effect>
            </EffectDefinition></Definitions>"#;
        let mut unread = Unread::new();
        let hit = &parse_composites(text, &mut unread)[&7];
        assert_eq!((hit.life, hit.parts.len(), hit.parts[0].kind), (Some(2.0), 1, Kind::Particle));
        assert_eq!(hit.parts[0].trigger.as_deref(), Some("ap_contact"));
        assert_eq!((&hit.parts[0].starts[..], &hit.parts[0].stops[..]), (&[0.2][..], &[0.6][..]));
        // The time of the unknown part goes with it, not to the part before.
        assert_eq!(unread.into_keys().collect::<Vec<_>>(), ["Effect SMELL", "Trigger"]);
        let rows = parse_rows(r#"<EffectDefinition id="3" boneName="HEAD" offsetY="1" color="1 0.5 0 1" definitionName="A.xml"/>"#);
        assert_eq!((rows[&3].bone.as_deref(), rows[&3].offset, rows[&3].color[1]), (Some("HEAD"), [0.0, 1.0, 0.0], 0.5));
    }
}
