//! The C functions the Swift shell in `ios/` calls, declared again in `ios/FreeRealms/Client.h`.
//! All of them belong to the main thread.
use crate::{
    app::Config,
    gpu::Options,
    input::Phase,
    sound::Out,
    surface::{Shown, instance},
};
use glam::{Vec2, Vec3};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    io::Write,
    sync::OnceLock,
};

static PROBLEM: OnceLock<CString> = OnceLock::new();

/// Log lines go to stderr, which Xcode and `simctl launch --console` show.
struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level()
            <= match metadata.target() {
                ours if ours.starts_with("fr_") => log::Level::Info,
                // One warning for nearly every sound of the game, about its comments.
                "symphonia_metadata::embedded::vorbis" => log::Level::Error,
                _ => log::Level::Warn,
            }
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            // `eprintln!` would panic when nobody reads any more.
            let _ = writeln!(std::io::stderr(), "[{} {}] {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

pub(crate) fn start_log() {
    if log::set_logger(&Stderr).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// # Safety
/// `text` is null or a string that ends in a zero byte.
pub(crate) unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}

/// Why [`fr_start`] failed, as a C string that lives as long as the app; null when it did not.
#[unsafe(no_mangle)]
pub extern "C" fn fr_problem() -> *const c_char {
    PROBLEM.get().map_or(std::ptr::null(), |problem| problem.as_ptr())
}

/// With `--script <file>` among the arguments the app plays that script in a world of its own
/// (`script.rs`); `--shots <folder>` is where its pictures go.
#[cfg(feature = "scripts")]
fn scripted(config: Config) -> Result<(Config, Option<crate::surface::Watch>), String> {
    use crate::script;
    let after = |name: &str| std::env::args().skip_while(|arg| arg != name).nth(1);
    let Some(path) = after("--script") else { return Ok((config, None)) };
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
    let shots = after("--shots").map_or_else(std::env::temp_dir, Into::into);
    let watch = script::Script::new(&text, &shots)?.watch();
    // `--sound file.wav` writes what would be heard; without it a script is silent.
    let sound = after("--sound").map(|file| Out::File(file.into()));
    Ok((Config { save: Some(script::world(None)?), asks: false, creator: std::env::args().any(|arg| arg == "--creator"), sound, ..config }, Some(watch)))
}

/// Start the client on a `CAMetalLayer`, with the game files in `folder` and the save in `save`.
/// The size is in pixels.
/// Null when the device cannot draw; [`fr_problem`] then says why.
///
/// # Safety
/// `layer` is a `CAMetalLayer` that outlives the client, and the folders are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_start(
    layer: *mut c_void,
    folder: *const c_char,
    save: *const c_char,
    width: u32,
    height: u32,
) -> *mut Shown {
    start_log();
    // SAFETY: the caller's promise.
    let (assets, save) = unsafe { (text(folder).into(), text(save).into()) };
    let config = Config { assets, save: Some(save), asks: true, sound: Some(Out::Device), ..Config::default() };
    #[cfg(feature = "scripts")]
    let (config, watch) = match scripted(config) {
        Ok(scripted) => scripted,
        Err(error) => {
            log::error!("SCRIPT FAILED: {error}");
            return std::ptr::null_mut();
        }
    };
    let instance = instance();
    let target = wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer);
    // SAFETY: the caller's promise.
    let shown = unsafe { instance.create_surface_unsafe(target) }
        .map_err(|e| e.to_string())
        .and_then(|surface| Shown::new(instance, surface, (width, height), Options::default(), config));
    match shown {
        #[cfg(feature = "scripts")]
        Ok(mut shown) => {
            shown.watch = watch;
            Box::into_raw(Box::new(shown))
        }
        #[cfg(not(feature = "scripts"))]
        Ok(shown) => Box::into_raw(Box::new(shown)),
        Err(error) => {
            log::error!("{error}");
            PROBLEM.get_or_init(|| CString::new(error.replace('\0', "")).unwrap_or_default());
            std::ptr::null_mut()
        }
    }
}

/// Look for the game files in another folder, or again in the same one when `folder` is null.
/// Whether they are there.
///
/// # Safety
/// `client` came from [`fr_start`]; `folder` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_open(client: *mut Shown, folder: *const c_char) -> bool {
    // SAFETY: the caller's promise.
    let (client, folder) = unsafe { (client.as_mut(), text(folder)) };
    client.is_some_and(|client| {
        client.app.open((!folder.is_empty()).then_some(folder.as_ref()));
        client.app.has_world()
    })
}

/// Whether there is a game to play, or one on its way. Otherwise the client shows why not.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_ready(client: *const Shown) -> bool {
    // SAFETY: the caller's promise.
    unsafe { client.as_ref() }.is_some_and(|client| client.app.playable())
}

/// The layer's size in pixels, pixels per point, and the safe area's insets in points.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_resize(
    client: *mut Shown,
    width: u32,
    height: u32,
    scale: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.resize(width, height, scale, [left, top, right, bottom]);
    }
}

/// A finger, in points: `phase` is 0 down, 1 moved, 2 up, 3 taken away by the system.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_touch(client: *mut Shown, id: u64, phase: u32, x: f32, y: f32) {
    let phase = match phase {
        0 => Phase::Down,
        1 => Phase::Move,
        2 => Phase::Up,
        _ => Phase::Cancel,
    };
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.input.touch(&client.app.screen, id, phase, Vec2::new(x, y) / client.app.zoom);
    }
}

/// The device can tell how it is held: the game may offer to steer with it.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_can_tilt(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.input.tilt.known = true;
    }
}

/// Whether the game wants [`fr_tilt`] now. Measure only while it does.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_wants_tilt(client: *const Shown) -> bool {
    // SAFETY: the caller's promise.
    unsafe { client.as_ref() }.is_some_and(|client| client.app.input.tilt.wanted)
}

/// Where down is on the screen: x to its right, y to its top, z out of it to the player.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_tilt(client: *mut Shown, x: f32, y: f32, z: f32) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.input.tilt.down = Vec3::new(x, y, z).try_normalize();
    }
}

/// Let go of every finger, as when the app loses the screen.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_release(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.input.release();
    }
}

/// The app is in the background: begin to save. Keep the app alive while [`fr_saving`].
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_leave(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.leave();
    }
}

/// Whether a save is still being written.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_saving(client: *const Shown) -> bool {
    // SAFETY: the caller's promise.
    unsafe { client.as_ref() }.is_some_and(|client| client.app.saving())
}

/// The system is short of memory: let go of what can be loaded again.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_low_memory(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.free_memory();
    }
}

/// Whether the phone's settings ask for less motion or fewer flashes; at the start and whenever the
/// app comes back. What the player chose in the game goes first.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_calm(client: *mut Shown, on: bool) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.set_calm(on);
    }
}

/// End the client: leave the world, save it, stop its server and free everything. Returns when
/// that is done. `client` is no longer valid.
///
/// # Safety
/// `client` is null or came from [`fr_start`], and was not stopped before. Its layer still exists.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_stop(client: *mut Shown) {
    if !client.is_null() {
        // SAFETY: the caller's promise; `fr_start` made it from a box.
        drop(unsafe { Box::from_raw(client) });
        log::info!("stopped");
    }
}

/// Whether the player asked to write a chat line since the last call.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_typing(client: *mut Shown) -> bool {
    // SAFETY: the caller's promise.
    unsafe { client.as_mut() }.is_some_and(|client| client.app.take_typing())
}

/// Where the line stands that is being written, in points.
#[repr(C)]
pub struct Place {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// The height of its letters.
    em: f32,
    /// 0 sentences, 1 a name with another after it, 2 the last name, 3 a word or a code, 4 a number.
    entry: u32,
}

/// Whether a line is being written, and where. The shell lays its own over that, or ends its writing.
///
/// # Safety
/// `client` came from [`fr_start`]; `place` can be written to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_line(client: *const Shown, place: *mut Place) -> bool {
    // SAFETY: the caller's promise.
    let (client, place) = unsafe { (client.as_ref(), place.as_mut()) };
    let (Some(line), Some(place)) = (client.and_then(|client| client.app.line()), place) else { return false };
    let size = line.rect.size();
    *place = Place { x: line.rect.min.x, y: line.rect.min.y, width: size.x, height: size.y, em: line.em, entry: line.entry as u32 };
    true
}

/// The system's keyboard covers so many points at the bottom of the screen.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_keyboard(client: *mut Shown, covered: f32) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.keyboard(covered);
    }
}

/// The font file of the letters in that line, to be freed with [`fr_free_text`].
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_letters(client: *const Shown) -> *mut c_char {
    // SAFETY: the caller's promise.
    let file = unsafe { client.as_ref() }.map(|client| client.app.letters());
    CString::new(file.map_or(String::new(), |file| file.to_string_lossy().into_owned())).unwrap_or_default().into_raw()
}

/// The text that the keyboard starts with, to be freed with [`fr_free_text`].
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_text(client: *const Shown) -> *mut c_char {
    // SAFETY: the caller's promise.
    let text = unsafe { client.as_ref() }.map_or("", |client| client.app.ui.text());
    CString::new(text).unwrap_or_default().into_raw()
}

/// # Safety
/// `text` came from [`fr_text`] and was not freed before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_free_text(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller's promise; `fr_text` made it so.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// What is being written, letter by letter; [`fr_say`] sends it.
///
/// # Safety
/// `client` came from [`fr_start`]; `line` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_write(client: *mut Shown, line: *const c_char) {
    // SAFETY: the caller's promise.
    let (client, line) = unsafe { (client.as_mut(), text(line)) };
    if let Some(client) = client {
        client.app.ui.write(&line, false);
    }
}

/// The keyboard went away; after return it says nothing new.
///
/// # Safety
/// `client` came from [`fr_start`]; `line` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_leave_line(client: *mut Shown, line: *const c_char) {
    // SAFETY: the caller's promise.
    let (client, line) = unsafe { (client.as_mut(), text(line)) };
    if let Some(client) = client {
        client.app.ui.leave_line(&line);
    }
}

/// Send a chat line.
///
/// # Safety
/// `client` came from [`fr_start`]; `line` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_say(client: *mut Shown, line: *const c_char) {
    // SAFETY: the caller's promise.
    let (client, line) = unsafe { (client.as_mut(), text(line)) };
    if let Some(client) = client {
        client.app.say(&line);
    }
}

/// Advance by `dt` seconds and draw.
///
/// # Safety
/// `client` came from [`fr_start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_frame(client: *mut Shown, dt: f32) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.frame(dt);
    }
}
