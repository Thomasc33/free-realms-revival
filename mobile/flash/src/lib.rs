//! Plays the original client's Scaleform movies (`.gfx`) with Ruffle, inside the native client's
//! own device and frame. The movies come from the player's packs; none of them is here.
//!
//! ```ignore
//! let mut movie = Movie::open(&stage, packs, "statuspools.gfx", (1024, 768))?;
//! movie.advance(seconds, &mut bridge);          // runs scripts, hands their commands to the bridge
//! movie.call("_root.OnMessage", &["OnConnectMsg".into()]);
//! movie.render();                               // only when something changed
//! movie.draw(&stage, &mut pass, viewport);      // every frame, or show `movie.texture()`
//! ```
mod convert;
mod files;
mod glue;
mod grids;
mod hand;
mod movie;
mod stage;
mod view;

pub use convert::{Sources, to_swf};
pub use files::Files;
pub use hand::Hand;
pub use movie::{Bridge, Movie, Stopped, Touch, Value};
pub use stage::{Rect, Stage};
pub use view::View;
