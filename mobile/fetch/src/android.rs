//! Android's half of `net.rs`, which is the system's own HTTPS and so Java's (`Web.java`), and the
//! functions that `Fetch.java` declares. Those belong to the main thread, and none waits for the
//! network.
use crate::{
    Fetcher,
    net::{AGENT, Ask, Fault, Head},
};
use jni::{
    Env, EnvUnowned, JavaVM,
    errors::ThrowRuntimeExAndDefault,
    jni_sig, jni_str,
    objects::{JByteArray, JClass, JLongArray, JObject, JString, JValue},
    refs::Global,
    sys::{jboolean, jlong},
};
use std::{
    path::Path,
    sync::{OnceLock, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

/// (R) Bounds a host that trickles; a large file goes on where it was. Silence is `Web.java`'s.
const LONGEST: Duration = Duration::from_secs(15 * 60);
/// What `Web.java` reads at once.
const PIECE: usize = 1 << 16;

struct Java {
    machine: JavaVM,
    /// A thread that Java did not start finds no classes of the app by itself.
    web: Global<JClass<'static>>,
}

static JAVA: OnceLock<Java> = OnceLock::new();

/// Call Java from any thread. An exception there is a bug here, for `Web.java` catches its own.
fn java<T>(run: impl FnOnce(&mut Env, &Java) -> jni::errors::Result<T>) -> Result<T, Fault> {
    let java = JAVA.get().ok_or(Fault::Host(None))?;
    java.machine.attach_current_thread(|env| run(env, java)).map_err(|error| {
        log::error!("download: {error}");
        Fault::Host(None)
    })
}

/// A number from `Web.java`: below zero it is why there is none.
fn number(n: i32) -> Result<usize, Fault> {
    usize::try_from(n).map_err(|_| match n {
        -1 => Fault::Offline,
        -2 => Fault::NotAllowed,
        _ => Fault::Host(None),
    })
}

/// An answer that is still arriving, on the thread that asked. Dropping it ends the transfer.
pub struct Answer {
    web: Global<JObject<'static>>,
    piece: Global<JByteArray<'static>>,
    since: Instant,
}

impl Answer {
    pub fn open(url: &str, ask: &Ask) -> Result<Self, Fault> {
        java(|env, java| {
            let (url, agent) = (JString::from_str(env, url)?, JString::from_str(env, AGENT)?);
            let sig = jni_sig!("(Ljava/lang/String;Ljava/lang/String;JZ)V");
            let (url, agent) = (JValue::Object(&url), JValue::Object(&agent));
            let args = [url, agent, JValue::Long(ask.from as jlong), JValue::Bool(ask.mobile_data)];
            let web = env.new_object(&java.web, sig, &args)?;
            let piece = JByteArray::new(env, PIECE)?;
            Ok(Self { web: env.new_global_ref(&web)?, piece: env.new_global_ref(&piece)?, since: Instant::now() })
        })
    }

    /// The player's wish to stop closes the connection too (`Fetch.java`), so no call waits long.
    fn stopped(ask: &Ask) -> Result<(), Fault> {
        if ask.stop.iter().any(|flag| flag.load(Relaxed)) { Err(Fault::Stopped) } else { Ok(()) }
    }

    pub fn head(&mut self, ask: &Ask) -> Result<Head, Fault> {
        Self::stopped(ask)?;
        let status = java(|env, _| env.call_method(&self.web, jni_str!("head"), jni_sig!("()I"), &[])?.i())?;
        Self::stopped(ask)?;
        let status = number(status)?.try_into().unwrap_or(0);
        java(|env, _| {
            let mut header = |name: &str| -> jni::errors::Result<Option<String>> {
                let name = JString::from_str(env, name)?;
                let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/String;");
                let value = env.call_method(&self.web, jni_str!("header"), sig, &[JValue::Object(&name)])?.l()?;
                if value.is_null() {
                    return Ok(None);
                }
                Ok(Some(env.cast_local::<JString>(value)?.try_to_string(env)?))
            };
            Ok(Head {
                status,
                length: header("Content-Length")?.and_then(|n| n.parse().ok()),
                range: header("Content-Range")?,
                retry_after: header("Retry-After")?.and_then(|n| n.parse().ok()),
                location: header("Location")?,
            })
        })
    }

    /// The next bytes; 0 at the end.
    pub fn read(&mut self, ask: &Ask, buffer: &mut [u8]) -> Result<usize, Fault> {
        Self::stopped(ask)?;
        if self.since.elapsed() > LONGEST {
            log::warn!("download: the host is too slow");
            return Err(Fault::Host(None));
        }
        let read = java(|env, _| {
            let args = [JValue::Object(&self.piece)];
            env.call_method(&self.web, jni_str!("read"), jni_sig!("([B)I"), &args)?.i()
        })?;
        Self::stopped(ask)?;
        let read = number(read)?.min(PIECE).min(buffer.len());
        java(|env, _| self.piece.get_region(env, 0, bytemuck::cast_slice_mut(&mut buffer[..read])))?;
        Ok(read)
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        let _ = java(|env, _| env.call_method(&self.web, jni_str!("close"), jni_sig!("()V"), &[])?.v());
    }
}

/// What this app can write now. The system may be able to make more room, but not by itself.
pub fn free_space(folder: &Path) -> Option<u64> {
    let free = java(|env, java| {
        let folder = JString::from_str(env, folder.to_string_lossy())?;
        let args = [JValue::Object(&folder)];
        env.call_static_method(&java.web, jni_str!("freeSpace"), jni_sig!("(Ljava/lang/String;)J"), &args)?.j()
    });
    free.ok().and_then(|bytes| u64::try_from(bytes).ok()).filter(|bytes| *bytes > 0)
}

/// # Safety
/// `fetch` came from `create`, and the caller is the main thread.
unsafe fn fetcher<'a>(fetch: jlong) -> &'a mut Fetcher {
    // SAFETY: the caller's promise.
    unsafe { &mut *(fetch as *mut Fetcher) }
}

/// Keep the downloads in `folder`, which is made if it is not there. 0 when it cannot be. It lives as
/// long as the process.
#[unsafe(no_mangle)]
extern "system" fn Java_org_freerealmsrevival_client_Fetch_create(
    mut env: EnvUnowned,
    _: JClass,
    web: JClass,
    folder: JString,
) -> jlong {
    env.with_env(|env| -> jni::errors::Result<jlong> {
        if JAVA.get().is_none() {
            let _ = JAVA.set(Java { machine: env.get_java_vm()?, web: env.new_global_ref(&web)? });
        }
        match Fetcher::new(folder.try_to_string(env)?.as_ref()) {
            Ok(fetcher) => Ok(Box::into_raw(Box::new(fetcher)) as jlong),
            Err(error) => {
                log::error!("download: {error}");
                Ok(0)
            }
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The game folder that is ready to play, or with `older` one of an earlier version; null without.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_folder<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    fetch: jlong,
    older: jboolean,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<JString> {
        // SAFETY: `Fetch.java` keeps the promise.
        let fetcher = unsafe { fetcher(fetch) };
        match if older { fetcher.older() } else { fetcher.folder() } {
            Some(folder) => JString::from_str(env, folder.to_string_lossy()),
            None => Ok(JString::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Fetch what is missing, over mobile data too if it is allowed. `repair` first reads everything.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_start(
    _: EnvUnowned,
    _: JClass,
    fetch: jlong,
    mobile_data: jboolean,
    repair: jboolean,
) {
    // SAFETY: `Fetch.java` keeps the promise.
    unsafe { fetcher(fetch) }.start(mobile_data, repair);
}

/// Whether the server in this app can play with the older files.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_olderPlays(_: EnvUnowned, _: JClass, fetch: jlong) -> jboolean {
    // SAFETY: `Fetch.java` keeps the promise.
    unsafe { fetcher(fetch) }.older_plays()
}

/// Give up on the update for now: the folder with the older files, whole again, or null if they cannot be played.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_goBack<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    fetch: jlong,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<JString> {
        // SAFETY: `Fetch.java` keeps the promise.
        match unsafe { fetcher(fetch) }.go_back() {
            Some(folder) => JString::from_str(env, folder.to_string_lossy()),
            None => Ok(JString::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Whether the player's own folder is of another release, see [`Fetcher::foreign`].
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_foreign<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    fetch: jlong,
    own: JString<'local>,
) -> jboolean {
    env.with_env(|env| -> jni::errors::Result<jboolean> {
        let own = own.try_to_string(env)?;
        // SAFETY: `Fetch.java` keeps the promise.
        Ok(unsafe { fetcher(fetch) }.foreign(own.as_ref()))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Names what the player's own folder lacks; null when that is nothing, or it is no game folder.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_lacks<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    fetch: jlong,
    own: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<JString> {
        let own = own.try_to_string(env)?;
        // SAFETY: `Fetch.java` keeps the promise.
        match unsafe { fetcher(fetch) }.lacks(own.as_ref()) {
            Some(text) => JString::from_str(env, text),
            None => Ok(JString::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// From now on `start` fetches what `own` lacks, or with null this app's own copy of the files.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_bring(
    mut env: EnvUnowned,
    _: JClass,
    fetch: jlong,
    own: JString,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let own = if own.is_null() { None } else { Some(own.try_to_string(env)?) };
        // SAFETY: `Fetch.java` keeps the promise.
        unsafe { fetcher(fetch) }.bring(own.as_deref().map(Path::new));
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Stop soon; what was fetched stays.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_pause(_: EnvUnowned, _: JClass, fetch: jlong) {
    // SAFETY: `Fetch.java` keeps the promise.
    unsafe { fetcher(fetch) }.pause();
}

/// [`crate::Status`]: phase, problem, done, total, need, disk.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_status<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass,
    fetch: jlong,
) -> JLongArray<'local> {
    env.with_env(|env| -> jni::errors::Result<JLongArray> {
        // SAFETY: `Fetch.java` keeps the promise.
        let status = unsafe { fetcher(fetch) }.status();
        let bytes = |n: u64| n.min(i64::MAX as u64) as jlong;
        let all = [
            status.phase as jlong,
            status.problem as jlong,
            bytes(status.done),
            bytes(status.total),
            bytes(status.need),
            bytes(status.disk),
        ];
        let array = JLongArray::new(env, all.len())?;
        array.set_region(env, 0, &all)?;
        Ok(array)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Remove earlier versions, once the game plays in this one.
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_org_freerealmsrevival_client_Fetch_tidy(_: EnvUnowned, _: JClass, fetch: jlong) {
    // SAFETY: `Fetch.java` keeps the promise.
    unsafe { fetcher(fetch) }.tidy();
}
