//! Readers for the original client's asset formats. They take bytes a player's own install
//! provides, never panic on them, and hold no game data.
pub mod adr;
pub mod cdt;
pub mod dds;
pub mod dme;
pub mod effects;
pub mod gr2;
pub mod pack;
pub mod reader;
pub mod tcg;
pub mod terrain;
pub mod xml;

pub use dds::{Format, Image};
pub use pack::{Packs, write_pack};
pub use reader::{Error, Reader, Result, name_hash};
