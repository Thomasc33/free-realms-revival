//! The client's effect tables and particle files, read on a thread of their own.
use crate::library::{Library, guarded};
use fr_assets::{
    Error,
    effects::{self, Blend, Composite, Kind, Particles, Row, Socket, Unread},
    reader::latin1,
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

/// What an effect number stands for.
#[derive(Default)]
pub struct Tables {
    pub composites: HashMap<i32, Composite>,
    pub particles: HashMap<i32, Row>,
    /// By skeleton, then by socket.
    pub sockets: HashMap<String, HashMap<String, Socket>>,
}

impl Tables {
    fn load(library: &Library) -> Self {
        let text = |name: &str, bytes: fr_assets::Result<Vec<u8>>| {
            let bytes = bytes.inspect_err(|error| library.failed(name, error));
            latin1(&bytes.unwrap_or_default())
        };
        let loose = |name: &str| text(name, library.read_loose(&format!("Resources/{name}")));
        let table = Kind::Particle.table();
        Self {
            composites: effects::parse_composites(&loose("ActorCompositeEffectDefinitions.xml"), &mut Unread::new()),
            particles: effects::parse_rows(&text(table, library.read(table))),
            sockets: effects::parse_sockets(&loose("ActorSockets.xml")),
        }
    }
}

/// A particle file with the pictures of its emitters on the graphics card.
pub struct File {
    pub particles: Particles,
    /// By emitter; `None` when its picture cannot be read, and it is not shown.
    pub materials: Vec<Option<Arc<wgpu::BindGroup>>>,
    /// By emitter: half a texel of its picture, as a share of the whole width.
    pub edges: Vec<f32>,
    /// Some of its particles come out of the actor's bones.
    pub on_bones: bool,
    /// Held so that the next file finds them in the cache.
    _textures: Vec<Arc<wgpu::TextureView>>,
}

impl File {
    /// About how many quads it makes.
    pub fn weight(&self) -> f32 {
        let one = |instance: &effects::Instance| {
            let emitter = &self.particles.emitters[instance.emitter];
            emitter.count as f32 * emitter.beam.map_or(1.0, |beam| beam.segments as f32)
        };
        self.particles.instances.iter().map(one).sum()
    }
}

fn load(library: &Library, name: &str) -> fr_assets::Result<File> {
    let particles = effects::parse_particles(&latin1(&library.read(name)?), &mut Unread::new());
    let particles = particles.ok_or(Error::Invalid("particle file"))?;
    let mut textures = Vec::new();
    let mut picture = |name: &Option<String>| {
        let name = name.as_deref()?;
        // Plain white squares would be worse than nothing.
        if !library.packs.contains(name) {
            library.failed(name, &Error::Missing(name.into()));
            return None;
        }
        let texture = library.texture(name);
        textures.push(texture.clone());
        Some(texture)
    };
    let mut edges = Vec::new();
    let materials = particles.emitters.iter().map(|emitter| {
        let material = &emitter.material;
        let color = picture(&material.texture);
        edges.push(color.as_ref().map_or(0.0, |color| 0.5 / color.texture().width() as f32));
        let (color, mask) = (color?, picture(&material.mask));
        let blend = match material.blend {
            Blend::Blend => 0,
            Blend::Screen => 1,
            Blend::Multiply => 2,
        };
        let flag = |on: bool| f32::from(u8::from(on));
        let kind = [material.scroll, flag(material.lit), flag(emitter.beam.is_some())];
        Some(Arc::new(library.effect_material(kind, blend, &color, mask.as_deref())))
    });
    let materials = materials.collect();
    let on_bones = particles.emitters.iter().any(|emitter| emitter.shape == effects::Shape::Skeleton);
    Ok(File { edges, on_bones, particles, materials, _textures: textures })
}

enum Done {
    Tables(Tables),
    File(String, Option<File>),
}

#[derive(Clone)]
pub enum State {
    Loading,
    Failed,
    Ready(Arc<File>),
}

pub struct Loader {
    jobs: Sender<String>,
    done: Receiver<Done>,
    pub tables: Option<Tables>,
    files: HashMap<String, State>,
}

impl Loader {
    pub fn new(library: Arc<Library>) -> Self {
        let (jobs, queue) = mpsc::channel::<String>();
        let (finished, done) = mpsc::channel();
        std::thread::spawn(move || {
            if finished.send(Done::Tables(guarded(|| Ok(Tables::load(&library))).unwrap_or_default())).is_err() {
                return;
            }
            for name in queue {
                let file = guarded(|| load(&library, &name)).inspect_err(|error| library.failed(&name, error)).ok();
                if finished.send(Done::File(name, file)).is_err() {
                    return;
                }
            }
        });
        Self { jobs, done, tables: None, files: HashMap::new() }
    }

    /// Take in what the thread has read.
    pub fn collect(&mut self) {
        for done in self.done.try_iter() {
            match done {
                Done::Tables(tables) => self.tables = Some(tables),
                Done::File(name, file) => {
                    self.files.insert(name, file.map_or(State::Failed, |file| State::Ready(Arc::new(file))));
                }
            }
        }
    }

    pub fn get(&mut self, name: &str) -> State {
        if let Some(state) = self.files.get(name) {
            return state.clone();
        }
        self.files.insert(name.into(), State::Loading);
        let _ = self.jobs.send(name.into());
        State::Loading
    }

    /// Forget the files that no effect uses.
    pub fn tidy(&mut self) {
        self.files.retain(|_, state| !matches!(state, State::Ready(file) if Arc::strong_count(file) == 1));
    }
}
