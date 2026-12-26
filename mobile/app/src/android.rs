//! The functions the Java shell in `android/` calls, declared again in its `Native.java`. Those that
//! take a client or a task belong to one thread, the shell's game thread.
use crate::{
    app::Config,
    backup,
    gpu::Options,
    input::Phase,
    session::State,
    sound::Out,
    surface::{Shown, instance},
    transfer::{Answer, Change, Standing, Transfer, broken_but_sealed, standing},
};
use glam::{Vec2, Vec3};
use jni::{
    Env, EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    objects::{JByteArray, JClass, JObject, JString},
    sys::{jboolean, jfloat, jint, jlong},
};
use ndk::native_window::NativeWindow;
use std::{fmt, sync::OnceLock};
use wgpu::rwh::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

/// Why a call failed. In Java it is a `RuntimeException`.
#[derive(Debug)]
struct Failed(String);

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failed {}

impl From<String> for Failed {
    fn from(why: String) -> Self {
        Self(why)
    }
}

impl From<jni::errors::Error> for Failed {
    fn from(error: jni::errors::Error) -> Self {
        Self(error.to_string())
    }
}

/// The view's window. The graphics surface made from it keeps it.
struct Window(NativeWindow);

impl Window {
    fn of(env: &Env, surface: &JObject) -> Result<Self, Failed> {
        // SAFETY: Java's compiler makes sure that it is a `Surface`, and `env` is this call's own.
        let window = unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) };
        window.map(Self).ok_or_else(|| Failed("the window is gone again".into()))
    }

    fn surface(self, instance: &wgpu::Instance) -> Result<wgpu::Surface<'static>, Failed> {
        instance.create_surface(self).map_err(|e| Failed(e.to_string()))
    }
}

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

/// # Safety
/// `client` came from `start` and was not stopped, and no other reference to it is in use.
unsafe fn shown<'a>(client: jlong) -> &'a mut Shown {
    // SAFETY: the caller's promise.
    unsafe { &mut *(client as *mut Shown) }
}

/// Give the app's context to the libraries that ask Android for something themselves, such as the
/// one for sound. Once for the life of the process.
fn introduce(env: &Env, context: &JObject) -> Result<(), Failed> {
    static KNOWN: OnceLock<()> = OnceLock::new();
    if KNOWN.get().is_none() {
        let (machine, context) = (env.get_java_vm()?, env.new_global_ref(context)?);
        // SAFETY: both are valid for as long as the process: there is one machine, and the
        // reference is never given back. Only the game thread comes here, and only once.
        unsafe { ndk_context::initialize_android_context(machine.get_raw().cast(), context.into_raw().cast()) };
        let _ = KNOWN.set(());
    }
    Ok(())
}

fn start_log() {
    // One warning of this module for nearly every sound of the game, about its comments.
    let mut filter = android_logger::FilterBuilder::new();
    filter.filter_level(log::LevelFilter::Info).filter_module("symphonia_metadata::embedded::vorbis", log::LevelFilter::Error);
    let config = android_logger::Config::default().with_tag("FreeRealms").with_max_level(log::LevelFilter::Info);
    android_logger::init_once(config.with_filter(filter.build()));
    // The system throws away what a program writes to stderr.
    std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
}

/// Before `start`: whether this is still the phone that the world in `save` was played on. `mark` is
/// what only this phone says, or empty when it says nothing; `device` is its name. See [`backup::arrive`].
#[unsafe(no_mangle)]
extern "system" fn Java_org_freerealmsrevival_client_Native_arrive(
    mut env: EnvUnowned,
    _: JClass,
    save: JString,
    mark: JString,
    device: JString,
) {
    start_log();
    env.with_env(|env| -> Result<(), Failed> {
        let (save, mark, device) = (save.try_to_string(env)?, mark.try_to_string(env)?, device.try_to_string(env)?);
        if let Err(error) = backup::arrive(save.as_ref(), &mark, &device) {
            log::error!("looking at the backup: {error}");
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Start the client on a `Surface`, with the game files in `folder` and the save in `save`. The
/// size is in pixels. `context` is the application's, not the activity's. `no_bc`: decode the textures
/// even if the graphics driver says that it takes them.
#[unsafe(no_mangle)]
extern "system" fn Java_org_freerealmsrevival_client_Native_start(
    mut env: EnvUnowned,
    _: JClass,
    context: JObject,
    surface: JObject,
    folder: JString,
    save: JString,
    width: jint,
    height: jint,
    no_bc: jboolean,
) -> jlong {
    start_log();
    env.with_env(|env| -> Result<jlong, Failed> {
        introduce(env, &context)?;
        let (folder, save) = (folder.try_to_string(env)?, save.try_to_string(env)?);
        let config = Config { assets: folder.into(), save: Some(save.into()), asks: true, sound: Some(Out::Device), ..Config::default() };
        let instance = instance();
        let surface = Window::of(env, &surface)?.surface(&instance)?;
        let size = (width.max(1) as u32, height.max(1) as u32);
        let shown = Shown::new(instance, surface, size, Options { no_bc }, config)?;
        Ok(Box::into_raw(Box::new(shown)) as jlong)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The view has a new window (`surface`), or none any more (null). When this returns, the old one
/// is no longer in use.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_surface(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    surface: JObject,
) {
    env.with_env(|env| -> Result<(), Failed> {
        // SAFETY: `Game.java` keeps the promise.
        let client = unsafe { shown(client) };
        client.set_surface(None);
        if !surface.is_null() {
            let surface = Window::of(env, &surface)?.surface(&client.instance)?;
            client.set_surface(Some(surface));
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The view's size in pixels, pixels per point, and what the system or a notch covers, in points.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_resize(
    _: EnvUnowned,
    _: JClass,
    client: jlong,
    width: jint,
    height: jint,
    scale: jfloat,
    left: jfloat,
    top: jfloat,
    right: jfloat,
    bottom: jfloat,
) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.resize(width.max(0) as u32, height.max(0) as u32, scale, [left, top, right, bottom]);
}

/// Open the game folder again, or another one (not null).
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_open(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    folder: JString,
) {
    env.with_env(|env| -> Result<(), Failed> {
        let folder = if folder.is_null() { None } else { Some(folder.try_to_string(env)?) };
        // SAFETY: `Game.java` keeps the promise.
        unsafe { shown(client) }.app.open(folder.as_deref().map(AsRef::as_ref));
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Whether there is a game to play, or one on its way. Otherwise the client shows why not.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_playable(_: EnvUnowned, _: JClass, client: jlong) -> jboolean {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.playable()
}

/// A finger, in points: `phase` is 0 down, 1 moved, 2 up, 3 taken away by the system.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_touch(
    _: EnvUnowned,
    _: JClass,
    client: jlong,
    id: jint,
    phase: jint,
    x: jfloat,
    y: jfloat,
) {
    let phase = match phase {
        0 => Phase::Down,
        1 => Phase::Move,
        2 => Phase::Up,
        _ => Phase::Cancel,
    };
    // SAFETY: `Game.java` keeps the promise.
    let app = &mut unsafe { shown(client) }.app;
    app.input.touch(&app.screen, id as u64, phase, Vec2::new(x, y) / app.zoom);
}

/// Let go of every finger, as when the system takes a gesture for itself.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_release(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.input.release();
}

/// The system's back: what Escape does on a computer. False when there is nothing to close.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_back(_: EnvUnowned, _: JClass, client: jlong) -> jboolean {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.back()
}

/// The app is in the background: begin to save. The shell keeps the process while `saving`.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_leave(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.leave();
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_saving(_: EnvUnowned, _: JClass, client: jlong) -> jboolean {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.saving()
}

/// The system is short of memory: let go of what can be loaded again.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_lowMemory(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.free_memory();
}

/// Whether that lasts, see [`crate::app::App::set_short_of_memory`].
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_shortOfMemory(_: EnvUnowned, _: JClass, client: jlong, on: jboolean) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.set_short_of_memory(on);
}

/// The device can tell how it is held: the game may offer to steer with it.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_canTilt(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.input.tilt.known = true;
}

/// Where down is on the screen: x to its right, y to its top, z out of it to the player.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_tilt(
    _: EnvUnowned,
    _: JClass,
    client: jlong,
    x: jfloat,
    y: jfloat,
    z: jfloat,
) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.input.tilt.down = Vec3::new(x, y, z).try_normalize();
}

/// Whether the phone's settings ask for less motion. What the player chose in the game goes first.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_calm(_: EnvUnowned, _: JClass, client: jlong, on: jboolean) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.set_calm(on);
}

/// End the client: leave the world, save it, stop its server and free everything. Returns when
/// that is done. `client` is no longer valid.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_stop(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `start` made it from a box, and `Game.java` calls this once.
    drop(unsafe { Box::from_raw(client as *mut Shown) });
    log::info!("stopped");
}

/// What the player has written so far; `done` when they pressed return.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_write(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    line: JString,
    done: jboolean,
) {
    env.with_env(|env| -> Result<(), Failed> {
        let line = line.try_to_string(env)?;
        // SAFETY: `Game.java` keeps the promise.
        unsafe { shown(client) }.app.ui.write(&line, done);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The text that the keyboard starts with.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_text<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    client: jlong,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString, Failed> {
        // SAFETY: `Game.java` keeps the promise.
        Ok(JString::from_str(env, unsafe { shown(client) }.app.ui.text())?)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Where the player writes now: x, y, width, height and the size of the letters in points, then what is
/// written there, as in [`crate::ui::Entry`]. Empty when nothing is.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_line<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    client: jlong,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString, Failed> {
        // SAFETY: `Game.java` keeps the promise.
        let line = unsafe { shown(client) }.app.line().map(|line| {
            let (at, size) = (line.rect.min, line.rect.size());
            format!("{} {} {} {} {} {}", at.x, at.y, size.x, size.y, line.em, line.entry as u32)
        });
        Ok(JString::from_str(env, line.unwrap_or_default())?)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The font file of the letters in that line.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_letters<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    client: jlong,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString, Failed> {
        // SAFETY: `Game.java` keeps the promise.
        Ok(JString::from_str(env, unsafe { shown(client) }.app.letters().to_string_lossy())?)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The system's keyboard covers so many points at the bottom of the screen.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_keyboard(_: EnvUnowned, _: JClass, client: jlong, covered: jfloat) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.keyboard(covered);
}

/// The keyboard went away; after return it says nothing new.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_leaveLine(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    line: JString,
) {
    env.with_env(|env| -> Result<(), Failed> {
        let line = line.try_to_string(env)?;
        // SAFETY: `Game.java` keeps the promise.
        unsafe { shown(client) }.app.ui.leave_line(&line);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Advance by `dt` seconds and draw. What the shell has to do now, added up: 1 the player wants to
/// write, 2 the player chose "World" in the menu, 4 the game wants `tilt`, for as long as it says so.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_frame(
    _: EnvUnowned,
    _: JClass,
    client: jlong,
    dt: jfloat,
) -> jint {
    // SAFETY: `Game.java` keeps the promise.
    let client = unsafe { shown(client) };
    client.frame(dt);
    jint::from(client.app.take_typing()) | jint::from(client.app.take_world()) << 1 | jint::from(client.app.input.tilt.wanted) << 2
}

/// What other sounds on the phone leave to the game: see `fr_sound::set_focus`. From any thread.
#[unsafe(no_mangle)]
extern "system" fn Java_org_freerealmsrevival_client_Native_focus(
    _: EnvUnowned,
    _: JClass,
    other_music: jboolean,
    silenced: jboolean,
) {
    fr_sound::set_focus(other_music, silenced);
}

// The player's own world and its way to and from their PC, as in `transfer_ios.rs`.

/// How it stands with the player's world: 0 played, asking who plays, starting or not there because the game
/// files are missing, 1 no world yet (or only that of a backup), 2 stopping, 3 stopped, 4 failed or it cannot
/// be saved.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_world(_: EnvUnowned, _: JClass, client: jlong) -> jint {
    // SAFETY: `Game.java` keeps the promise.
    match unsafe { shown(client) }.app.world_state() {
        None | Some(State::Connecting | State::Choosing | State::Playing) => 0,
        Some(State::NoWorld) => 1,
        Some(State::Stopping) => 2,
        Some(State::Held) => 3,
        Some(State::Failed(_) | State::Unsaved(_)) => 4,
    }
}

/// What there is to play: 0 nothing, 1 the world of the phone's backup, which `fromBackup` brings back,
/// 2 a world.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_standing(_: EnvUnowned, _: JClass, client: jlong) -> jint {
    // SAFETY: `Game.java` keeps the promise.
    match unsafe { shown(client) }.app.solo().map(|config| standing(&config)) {
        Ok(Standing::Kept) => 1,
        Ok(Standing::World) => 2,
        Ok(Standing::Nothing) | Err(_) => 0,
    }
}

/// Whether the world here cannot be read, and `fromBackup` can bring back the one of the backup.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_broken(_: EnvUnowned, _: JClass, client: jlong) -> jboolean {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.solo().is_ok_and(|config| broken_but_sealed(&config))
}

/// Make a new world for a player who has none.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_newWorld(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.new_world();
}

/// Save the world and stop it; `world` says when that is done. `open` goes on.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_hold(_: EnvUnowned, _: JClass, client: jlong) {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { shown(client) }.app.hold();
}

fn task(transfer: Transfer) -> jlong {
    Box::into_raw(Box::new(transfer)) as jlong
}

/// Meet the PC that shows `code`. The world must be stopped, or not be there yet. 0 without game
/// files. `device` is this device's name.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_join(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    device: JString,
    code: JString,
) -> jlong {
    env.with_env(|env| -> Result<jlong, Failed> {
        let (device, code) = (device.try_to_string(env)?, code.try_to_string(env)?);
        // SAFETY: `Game.java` keeps the promise.
        let config = unsafe { shown(client) }.app.solo();
        Ok(config.map_or(0, |config| task(Transfer::with_pc(config, device, code))))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Go on with the world of the phone's backup. As `join` otherwise.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_fromBackup(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    device: JString,
) -> jlong {
    env.with_env(|env| -> Result<jlong, Failed> {
        let device = device.try_to_string(env)?;
        // SAFETY: `Game.java` keeps the promise.
        let config = unsafe { shown(client) }.app.solo();
        Ok(config.map_or(0, |config| task(Transfer::from_backup(config, device))))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// List the earlier worlds: at once when `name` is null, or after deleting that one. With `restore`
/// go back to it instead. As `join` otherwise.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_earlier(
    mut env: EnvUnowned,
    _: JClass,
    client: jlong,
    device: JString,
    name: JString,
    restore: jboolean,
) -> jlong {
    env.with_env(|env| -> Result<jlong, Failed> {
        let change = if restore { Change::Restore } else { Change::Forget };
        let change = if name.is_null() { None } else { Some((name.try_to_string(env)?, change)) };
        let device = device.try_to_string(env)?;
        // SAFETY: `Game.java` keeps the promise.
        let config = unsafe { shown(client) }.app.solo();
        Ok(config.map_or(0, |config| task(Transfer::earlier(config, device, change))))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// # Safety
/// `task` came from `join`, `fromBackup` or `earlier` and was not ended, and no other reference to it is in use.
unsafe fn transfer<'a>(task: jlong) -> &'a mut Transfer {
    // SAFETY: the caller's promise.
    unsafe { &mut *(task as *mut Transfer) }
}

/// [`crate::transfer::Status`] as JSON.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_status<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    task: jlong,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString, Failed> {
        // SAFETY: `Game.java` keeps the promise.
        let status = unsafe { transfer(task) }.status();
        let json = serde_json::to_string(&status).map_err(|error| Failed(error.to_string()))?;
        Ok(JString::from_str(env, json)?)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The player's answer: 0 yes, 1 this device's world, 2 the PC's, 3 yes to the people. Ignored when
/// another question is there.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_answer(_: EnvUnowned, _: JClass, task: jlong, answer: jint) {
    let answer = match answer {
        1 => Answer::Mine,
        2 => Answer::Theirs,
        3 => Answer::People,
        _ => Answer::Yes,
    };
    // SAFETY: `Game.java` keeps the promise.
    unsafe { transfer(task) }.answer(answer);
}

/// Stop the task. False while the world is just being replaced, which takes a moment.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_cancel(_: EnvUnowned, _: JClass, task: jlong) -> jboolean {
    // SAFETY: `Game.java` keeps the promise.
    unsafe { transfer(task) }.cancel()
}

/// Free the task, which cancels it if it still runs. `task` is no longer valid.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Native_end(_: EnvUnowned, _: JClass, task: jlong) {
    // SAFETY: `join`, `fromBackup` or `earlier` made it from a box, and `Game.java` calls this once.
    drop(unsafe { Box::from_raw(task as *mut Transfer) });
}

/// The text of a QR code in a grey picture, or null. `row` is the bytes from one line to the next.
/// The text may be a secret, so it is not logged. From any thread.
#[unsafe(no_mangle)]
extern "system" fn Java_org_freerealmsrevival_client_Native_code<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    grey: JByteArray,
    width: jint,
    height: jint,
    row: jint,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString, Failed> {
        let size = |n: jint| usize::try_from(n).unwrap_or(0);
        let (width, height, row) = (size(width), size(height), size(row));
        let mut bytes = vec![0i8; grey.len(env)?];
        grey.get_region(env, 0, &mut bytes)?;
        if width == 0 || height == 0 || row < width || bytes.len() < row * (height - 1) + width {
            return Ok(JString::null());
        }
        let mut picture = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| bytes[y * row + x] as u8);
        let text = picture.detect_grids().into_iter().find_map(|grid| Some(grid.decode().ok()?.1));
        Ok(text.map(|text| JString::from_str(env, text)).transpose()?.unwrap_or_default())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
