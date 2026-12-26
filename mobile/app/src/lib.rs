//! The native Free Realms client. `app` is the game without a window; `window` (winit, on a
//! computer), `ios` and `android` are the shells around it.
mod actor;
pub mod age;
#[cfg(target_os = "android")]
mod android;
pub mod app;
pub mod backup;
mod cast;
mod clock;
mod creator;
mod effects;
// Features are still being written: what none of them uses yet is no mistake.
#[allow(dead_code)]
mod feature;
mod features;
#[allow(dead_code)]
mod flash;
mod fonts;
pub mod gpu;
mod ground;
mod hud;
mod icons;
pub mod input;
#[cfg(target_os = "ios")]
mod ios;
mod library;
mod limits;
mod pace;
mod rescue;
mod scene;
#[cfg(any(feature = "scripts", not(any(target_os = "ios", target_os = "android"))))]
pub mod script;
#[cfg(test)]
mod server_rules;
mod session;
mod sight;
mod sky;
pub mod sound;
#[allow(dead_code)]
mod stage;
pub mod surface;
mod taps;
pub mod transfer;
#[cfg(target_os = "ios")]
mod transfer_ios;
#[allow(dead_code)]
mod ui;
mod way_out;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod window;
mod worlds;

#[cfg(all(feature = "scripts", target_os = "ios", not(target_abi = "sim")))]
compile_error!("the staff commands of `scripts` do not belong on a real iPhone");

/// The download's functions for the shell, in the same library.
#[cfg(target_os = "ios")]
pub use fr_fetch::ios as fetch;
#[cfg(target_os = "android")]
pub use fr_fetch::android as fetch;
