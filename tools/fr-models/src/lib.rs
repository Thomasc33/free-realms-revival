//! Model files of the 2014 client: meshes (`.dme`), materials (`.dma`), actors (`.adr`),
//! skeletons (`.dsk`) and animation clips (`.gr2`). Made here from glTF, and checked here when they
//! come from a stranger.
//!
//! The check is narrow on purpose. The client trusts these files, so [`check`] reads one, writes it
//! again with our own writer, and wants the same bytes back. What this tool cannot say, a pack
//! cannot carry: no trailing data, no unused field, no compression.
//!
//! The layouts were learned by reading the files of an installed client. No file of the game is in
//! here.
pub mod actor;
pub mod bytes;
pub mod clip;
pub mod gltf;
pub mod mesh;
pub mod recipe;
pub mod skeleton;

/// What a pack may hold at most. (R) All are above what the game's own rides and clothes need, and
/// far below what its number types allow.
pub mod limits {
    /// The largest real mesh has 17,242.
    pub const VERTICES: usize = 20_000;
    pub const TRIANGLES: usize = 30_000;
    pub const MATERIALS: usize = 8;
    pub const DRAWS: usize = 32;
    /// Joints one draw may use. No mesh of the game has more: the shader holds 24.
    pub const PALETTE: usize = 24;
    pub const JOINTS: usize = 96;
    pub const NAME: usize = 64;
    /// Metres from the origin, for points of a mesh and moves of a joint.
    pub const SIZE: f32 = 32.0;
    pub const SECONDS: f32 = 30.0;
    pub const KEYS: usize = 2_000;
    pub const ROWS: usize = 64;
    pub const SOUND_FILES: usize = 8;
    /// The furthest of the game's own is 97.
    pub const REACH: f32 = 100.0;
    pub const FILE: usize = 8 << 20;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

pub(crate) fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Error(why.into()))
}

/// Check one model file by what is in it. Returns the files it needs (textures, skeleton, clips, sounds),
/// in small letters: the caller must know that each is in the pack, or is the game's own.
pub fn check(name: &str, bytes: &[u8]) -> Result<Vec<String>> {
    if bytes.len() > limits::FILE {
        return fail("this file is too big");
    }
    let (again, needs) = match name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "dme" if mesh::Mesh::is_old(bytes) => return mesh::Mesh::read(bytes).map(|m| m.needs()),
        "dme" => mesh::Mesh::read(bytes).map(|m| (m.write(), m.needs()))?,
        "dma" => mesh::read_materials(bytes).map(|m| (mesh::write_materials(&m), mesh::textures(&m)))?,
        "adr" => actor::Actor::read(bytes).map(|a| (a.write(), a.needs()))?,
        "dsk" => skeleton::read(bytes).map(|s| (skeleton::write(&s), Vec::new()))?,
        "gr2" => clip::Clip::read(bytes).map(|c| (c.write(), Vec::new()))?,
        _ => return fail("this is not a model file (.dme, .dma, .adr, .dsk, .gr2)"),
    };
    if again? != bytes {
        return fail("this file was not made with fr-models, or is damaged");
    }
    Ok(needs)
}

/// Whether the first release of fr-models, and the launcher with it, refuses this model file, which
/// [`check`] has passed: a mesh whose parts are not numbered like its materials. It does not know a
/// model with sounds either, which the caller sees by what the model needs.
pub fn is_newer(name: &str, bytes: &[u8]) -> bool {
    name.to_ascii_lowercase().ends_with(".dme") && !mesh::Mesh::is_old(bytes)
}

/// A file name the client can open and that cannot leave its folder.
pub(crate) fn file_name(name: &str, extensions: &[&str]) -> Result<()> {
    let plain = !name.is_empty()
        && name.len() <= limits::NAME
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    let known = name.rsplit_once('.').is_some_and(|(_, e)| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if plain && known {
        Ok(())
    } else {
        fail(format!("{name:?} is not a usable file name ({})", extensions.join(", ")))
    }
}

/// Names of joints, slots and colours.
pub(crate) fn word(name: &str) -> Result<()> {
    let good = (1..=limits::NAME).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_- ".contains(&b));
    if good { Ok(()) } else { fail(format!("{name:?} is not a usable name")) }
}

/// The client's hash of a name (signed one-at-a-time).
pub fn name_hash(name: &str) -> u32 {
    let mut h = 0i32;
    for c in name.bytes() {
        h = h.wrapping_add(i32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15) as u32
}
