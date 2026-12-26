//! The C functions the Swift shell calls, declared again in `ios/FreeRealms/Fetch.h`. All of them
//! belong to the main thread, and none waits for the network.
use crate::Fetcher;
use std::ffi::{CStr, CString, c_char};

pub struct Fetch {
    fetcher: Fetcher,
    folder: CString,
    lacks: CString,
}

/// [`crate::Status`] in C: `phase` and `problem` are the numbers of the Rust names.
#[repr(C)]
pub struct FetchStatus {
    phase: u32,
    problem: u32,
    done: u64,
    total: u64,
    need: u64,
    disk: u64,
}

/// Keep the downloads in `folder`, which is made if it is not there. Null when it cannot be.
///
/// # Safety
/// `folder` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_new(folder: *const c_char) -> *mut Fetch {
    // SAFETY: the caller's promise.
    let folder = unsafe { CStr::from_ptr(folder) }.to_string_lossy();
    match Fetcher::new(folder.as_ref().as_ref()) {
        Ok(fetcher) => Box::into_raw(Box::new(Fetch { fetcher, folder: CString::default(), lacks: CString::default() })),
        Err(error) => {
            log::error!("download: {error}");
            std::ptr::null_mut()
        }
    }
}

/// The game folder that is ready to play, or with `older` one of an earlier version. Null when
/// there is none. The text lives until the next call.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_folder(fetch: *mut Fetch, older: bool) -> *const c_char {
    // SAFETY: the caller's promise.
    let Some(fetch) = (unsafe { fetch.as_mut() }) else { return std::ptr::null() };
    let folder = if older { fetch.fetcher.older() } else { fetch.fetcher.folder() };
    match folder.and_then(|folder| CString::new(folder.into_os_string().into_encoded_bytes()).ok()) {
        Some(folder) => {
            fetch.folder = folder;
            fetch.folder.as_ptr()
        }
        None => std::ptr::null(),
    }
}

/// Fetch what is missing, over mobile data too if it is allowed. `repair` first reads everything.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_start(fetch: *mut Fetch, mobile_data: bool, repair: bool) {
    // SAFETY: the caller's promise.
    if let Some(fetch) = unsafe { fetch.as_mut() } {
        fetch.fetcher.start(mobile_data, repair);
    }
}

/// Whether the server in this app can play with the older files, see [`Fetcher::older_plays`].
///
/// # Safety
/// `fetch` came from `fr_fetch_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_older_plays(fetch: *const Fetch) -> bool {
    // SAFETY: the caller's promise.
    unsafe { fetch.as_ref() }.is_some_and(|fetch| fetch.fetcher.older_plays())
}

/// Give up on the update for now. Null unless the server in this app can play with the older files, else their
/// folder, whole again. The text is good until the next call.
///
/// # Safety
/// As for [`fr_fetch_folder`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_go_back(fetch: *mut Fetch) -> *const c_char {
    // SAFETY: the caller's promise.
    let Some(fetch) = (unsafe { fetch.as_mut() }) else { return std::ptr::null() };
    match fetch.fetcher.go_back().and_then(|folder| CString::new(folder.into_os_string().into_encoded_bytes()).ok()) {
        Some(folder) => {
            fetch.folder = folder;
            fetch.folder.as_ptr()
        }
        None => std::ptr::null(),
    }
}

/// Names what the player's own folder `own` lacks. Null when that is nothing, or it is no game folder. The text
/// lives until the next call.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`], and `own` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_lacks(fetch: *mut Fetch, own: *const c_char) -> *const c_char {
    // SAFETY: the caller's promise.
    let (Some(fetch), own) = (unsafe { fetch.as_mut() }, unsafe { CStr::from_ptr(own) }) else { return std::ptr::null() };
    match fetch.fetcher.lacks(own.to_string_lossy().as_ref().as_ref()).and_then(|text| CString::new(text).ok()) {
        Some(text) => {
            fetch.lacks = text;
            fetch.lacks.as_ptr()
        }
        None => std::ptr::null(),
    }
}

/// Whether `own` is of another release, see [`Fetcher::foreign`].
///
/// # Safety
/// As for [`fr_fetch_lacks`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_foreign(fetch: *const Fetch, own: *const c_char) -> bool {
    // SAFETY: the caller's promise.
    let (fetch, own) = unsafe { (fetch.as_ref(), CStr::from_ptr(own)) };
    fetch.is_some_and(|fetch| fetch.fetcher.foreign(own.to_string_lossy().as_ref().as_ref()))
}

/// From now on [`fr_fetch_start`] fetches what `own` lacks, or with null this app's own copy of the files.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`], and `own` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_bring(fetch: *mut Fetch, own: *const c_char) {
    // SAFETY: the caller's promise.
    let Some(fetch) = (unsafe { fetch.as_mut() }) else { return };
    // SAFETY: the caller's promise.
    let own = (!own.is_null()).then(|| unsafe { CStr::from_ptr(own) }.to_string_lossy());
    fetch.fetcher.bring(own.as_ref().map(|own| own.as_ref().as_ref()));
}

/// Stop soon; what was fetched stays.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_pause(fetch: *mut Fetch) {
    // SAFETY: the caller's promise.
    if let Some(fetch) = unsafe { fetch.as_mut() } {
        fetch.fetcher.pause();
    }
}

/// How it goes.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_status(fetch: *const Fetch) -> FetchStatus {
    // SAFETY: the caller's promise.
    let status = unsafe { fetch.as_ref() }.map(|fetch| fetch.fetcher.status()).unwrap_or_default();
    FetchStatus {
        phase: status.phase as u32,
        problem: status.problem as u32,
        done: status.done,
        total: status.total,
        need: status.need,
        disk: status.disk,
    }
}

/// Remove earlier versions, once the game plays in this one.
///
/// # Safety
/// `fetch` came from [`fr_fetch_new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_tidy(fetch: *mut Fetch) {
    // SAFETY: the caller's promise.
    if let Some(fetch) = unsafe { fetch.as_mut() } {
        fetch.fetcher.tidy();
    }
}

/// Stop and free everything; returns when that is done. `fetch` is no longer valid.
///
/// # Safety
/// `fetch` is null or came from [`fr_fetch_new`], and was not ended before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fr_fetch_end(fetch: *mut Fetch) {
    if !fetch.is_null() {
        // SAFETY: the caller's promise; `fr_fetch_new` made it from a box.
        drop(unsafe { Box::from_raw(fetch) });
    }
}
