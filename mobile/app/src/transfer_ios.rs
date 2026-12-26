//! The C functions behind the screens for the player's world, declared again in
//! `ios/FreeRealms/Transfer.h`. All of them belong to the main thread, and none waits.
use crate::{
    backup,
    ios::text,
    session::State,
    surface::Shown,
    transfer::{Answer, Change, Standing, Transfer, broken_but_sealed, standing},
};
use std::ffi::{CString, c_char};

pub struct Task {
    transfer: Transfer,
    status: CString,
}

impl Task {
    fn boxed(transfer: Transfer) -> *mut Self {
        Box::into_raw(Box::new(Self { transfer, status: CString::default() }))
    }
}

/// Before [`crate::ios::fr_start`]: whether this is still the phone that the world in `save` was played on.
/// `mark` is what the keychain item says that never leaves a phone, or null when the keychain gave no
/// answer; `device` is this device's name. See [`backup::arrive`].
///
/// # Safety
/// `save` and `device` are C strings, and `mark` is null or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_arrive(save: *const c_char, mark: *const c_char, device: *const c_char) {
    crate::ios::start_log();
    // SAFETY: the caller's promise.
    let (save, mark, device) = unsafe { (text(save), text(mark), text(device)) };
    if let Err(error) = backup::arrive(save.as_ref(), &mark, &device) {
        log::error!("looking at the backup: {error}");
    }
}

/// What there is to play: 0 nothing, 1 the world of the phone's backup, which [`fr_transfer_backup`]
/// brings back, 2 a world.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world_standing(client: *const Shown) -> u32 {
    // SAFETY: the caller's promise.
    match unsafe { client.as_ref() }.map(|client| client.app.solo()) {
        Some(Ok(config)) => match standing(&config) {
            Standing::Nothing => 0,
            Standing::Kept => 1,
            Standing::World => 2,
        },
        _ => 0,
    }
}

/// Whether the world here cannot be read, and [`fr_transfer_backup`] can bring back the one of the backup.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world_broken(client: *const Shown) -> bool {
    // SAFETY: the caller's promise.
    let solo = unsafe { client.as_ref() }.map(|client| client.app.solo());
    matches!(solo, Some(Ok(config)) if broken_but_sealed(&config))
}

/// Go on with the world of the phone's backup. As [`fr_transfer_join`] otherwise.
///
/// # Safety
/// `client` came from `fr_start`; `device` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_backup(client: *const Shown, device: *const c_char) -> *mut Task {
    // SAFETY: the caller's promise.
    let (client, device) = unsafe { (client.as_ref(), text(device)) };
    match client.map(|client| client.app.solo()) {
        Some(Ok(config)) => Task::boxed(Transfer::from_backup(config, device)),
        _ => std::ptr::null_mut(),
    }
}

/// How it stands with the player's world: 0 played, asking who plays, starting or not there because the game files
/// are missing, 1 no world yet (or only that of a backup), 2 stopping, 3 stopped, 4 failed or it cannot
/// be saved.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world(client: *mut Shown) -> u32 {
    // SAFETY: the caller's promise.
    match unsafe { client.as_mut() }.and_then(|client| client.app.world_state()) {
        None | Some(State::Connecting | State::Choosing | State::Playing) => 0,
        Some(State::NoWorld) => 1,
        Some(State::Stopping) => 2,
        Some(State::Held) => 3,
        Some(State::Failed(_) | State::Unsaved(_)) => 4,
    }
}

/// Whether the player chose "World" in the menu since the last call.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world_wanted(client: *mut Shown) -> bool {
    // SAFETY: the caller's promise.
    unsafe { client.as_mut() }.is_some_and(|client| client.app.take_world())
}

/// Make a new world for a player who has none.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world_new(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.new_world();
    }
}

/// Save the world and stop it; [`fr_world`] says when that is done. `fr_open` goes on.
///
/// # Safety
/// `client` came from `fr_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_world_hold(client: *mut Shown) {
    // SAFETY: the caller's promise.
    if let Some(client) = unsafe { client.as_mut() } {
        client.app.hold();
    }
}

/// Meet the PC that shows `code`. The world must be stopped, or not be there yet. Null without game
/// files.
///
/// # Safety
/// `client` came from `fr_start`; `device`, this device's name, and `code` are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_join(
    client: *const Shown,
    device: *const c_char,
    code: *const c_char,
) -> *mut Task {
    // SAFETY: the caller's promise.
    let (client, device, code) = unsafe { (client.as_ref(), text(device), text(code)) };
    match client.map(|client| client.app.solo()) {
        Some(Ok(config)) => Task::boxed(Transfer::with_pc(config, device, code)),
        _ => std::ptr::null_mut(),
    }
}

/// List the earlier worlds: at once when `name` is null, or after deleting that one. With `restore`
/// go back to it instead. As [`fr_transfer_join`] otherwise.
///
/// # Safety
/// `client` came from `fr_start`; `device` is a C string and `name` null or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_earlier(
    client: *const Shown,
    device: *const c_char,
    name: *const c_char,
    restore: bool,
) -> *mut Task {
    // SAFETY: the caller's promise.
    let (client, device, name) = unsafe { (client.as_ref(), text(device), text(name)) };
    let change = if restore { Change::Restore } else { Change::Forget };
    match client.map(|client| client.app.solo()) {
        Some(Ok(config)) => {
            Task::boxed(Transfer::earlier(config, device, (!name.is_empty()).then_some((name, change))))
        }
        _ => std::ptr::null_mut(),
    }
}

/// [`crate::transfer::Status`] as JSON. The text lives until the next call.
///
/// # Safety
/// `task` came from a function above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_status(task: *mut Task) -> *const c_char {
    // SAFETY: the caller's promise.
    let Some(task) = (unsafe { task.as_mut() }) else { return std::ptr::null() };
    let json = serde_json::to_vec(&task.transfer.status()).unwrap_or_default();
    task.status = CString::new(json).unwrap_or_default();
    task.status.as_ptr()
}

/// The player's answer: 0 yes, 1 this device's world, 2 the PC's, 3 yes to the people. Ignored when
/// another question is there.
///
/// # Safety
/// `task` came from a function above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_answer(task: *mut Task, answer: u32) {
    let answer = match answer {
        1 => Answer::Mine,
        2 => Answer::Theirs,
        3 => Answer::People,
        _ => Answer::Yes,
    };
    // SAFETY: the caller's promise.
    if let Some(task) = unsafe { task.as_mut() } {
        task.transfer.answer(answer);
    }
}

/// Stop the task. False while the world is just being replaced, which takes a moment.
///
/// # Safety
/// `task` came from a function above.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_cancel(task: *mut Task) -> bool {
    // SAFETY: the caller's promise.
    unsafe { task.as_mut() }.is_none_or(|task| task.transfer.cancel())
}

/// Free the task, which cancels it if it still runs. `task` is no longer valid.
///
/// # Safety
/// `task` is null or came from a function above, and was not ended before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_transfer_end(task: *mut Task) {
    if !task.is_null() {
        // SAFETY: the caller's promise; it was made from a box.
        drop(unsafe { Box::from_raw(task) });
    }
}
