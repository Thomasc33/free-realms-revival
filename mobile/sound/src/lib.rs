//! The original client's sound, from the files of a player's own install: its tables say what a
//! sound is ([`tables`], [`actor`]), [`Sounds`] decides what is heard, a feeder thread decodes the
//! packs piece by piece, and [`Mixer`] adds it up on the device's audio thread.
//!
//! An app holds one [`Audio`], calls [`Audio::update`] every frame, and says things like
//! `audio.sounds.play(id, At::Point(place))`. A number that is unknown, or a file the player does not
//! have, is silence and never an error: the original names thousands of files it never shipped.
pub mod actor;
pub mod decode;
mod feeder;
mod mixer;
mod output;
mod places;
mod player;
mod random;
mod recording;
pub mod tables;

pub use actor::ActorSounds;
pub use feeder::Feeder;
pub use mixer::{Mixer, Stats};
pub use output::{Audio, Out};
#[cfg(target_os = "android")]
pub use output::set_focus;
pub use player::{At, Handle, Listener, Sounds, Volumes};
pub use recording::Recording;
