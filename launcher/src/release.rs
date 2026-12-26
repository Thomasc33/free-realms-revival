//! The local server from GitHub Releases: installed on first use, checked on each start.
//! Built on `patch.rs` (URL rules, resumable size+SHA-256 verified downloads, manifest checks).
//! Remote bytes are untrusted until they match the release manifest; nothing here executes them.
//! The manifest must carry an Ed25519 signature (`server-manifest.json.sig`, 64 raw bytes; other
//! systems than Windows x64 have manifests of their own, see [`manifest_name`]) from
//! the release key pinned below, so control of the GitHub repository alone cannot push binaries
//! to existing installs. The private key never leaves the maintainer's machine.
//!
//! Inside `server/`: files named by the manifest are managed. `state/` is never touched (a
//! manifest naming it is refused). `keys/` and `*.key` files are created when missing and never
//! overwritten. Hidden names (manifest paths cannot start with a dot) hold launcher state:
//! `.osfr-release.json` (the installed manifest, written last), `.osfr-release.json.sig` (its
//! signature, which tells our own releases from upstream's in the same folder), `.update-stage/`
//! (verified downloads), `.update-old/` (files the swap moved aside) and `.update-journal` (a swap in
//! progress, so a crash can be rolled back).
use crate::{
    Result, bounded_read, hard_link, io_error, no_link,
    patch::{
        Entry, Limits, MANIFEST_LIMIT, Manifest, PART, Progress, Url, backoff, cancelled, download,
        fetch_bytes, fetch_optional, hash_reader, matches, parse, root, target, valid_path,
    },
    platform::{self, WINDOWS_X64},
};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

/// This project's repository. One release tag carries both the server and the launcher.
pub const REPO: &str = "Thomasc33/free-realms-revival";
/// Where the server files this project does not change are published (see [`Entry::upstream`]).
const UPSTREAM_REPO: &str = "FadedSociety/free-realms-expanded";
/// Ends the error for a release that has nothing for this kind of computer.
pub const NOT_FOR_THIS_COMPUTER: &str = "Nothing was changed.";

/// `kind` is "server" or "launcher". Every kind of computer has a manifest of its own. Windows x64
/// has the plain name, the only one there was when its first launchers went out; the others also
/// state their `platform` inside, under the signature, so that no one can pass one off as another.
pub fn manifest_name(kind: &str, platform: &str) -> String {
    if platform == WINDOWS_X64 {
        format!("{kind}-manifest.json")
    } else {
        format!("{kind}-manifest-{platform}.json")
    }
}

/// The signed manifest of `kind` in release `tag`, for `source`'s kind of computer and no other.
fn signed_manifest(
    source: &ReleaseSource,
    kind: &str,
    tag: &str,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<(Manifest, Vec<u8>, Vec<u8>)> {
    let base = source.download_base.trim_end_matches('/');
    let name = manifest_name(kind, source.platform);
    let url = Url::release(&format!("{base}/{tag}/{name}"))?;
    let signature_url = Url::release(&format!("{base}/{tag}/{name}.sig"))?;
    let time = std::time::Duration::from_secs(30);
    let raw = attempt(cancel, 3, || fetch_optional(&url, MANIFEST_LIMIT, time, cancel))?
        .ok_or_else(|| not_published(kind, tag, source.platform))?;
    let signature = attempt(cancel, 3, || fetch_bytes(&signature_url, 64, cancel))?;
    verify(&source.key, &raw, &signature)?;
    let manifest = parse(&raw, limits)?;
    if manifest.tag.as_deref() != Some(tag) {
        return Err(format!("The {kind} manifest is for a different release."));
    }
    if !is_for(&manifest, source.platform) {
        return Err(format!("The {kind} manifest is for a different kind of computer. {NOT_FOR_THIS_COMPUTER}"));
    }
    Ok((manifest, raw, signature))
}

fn not_published(kind: &str, tag: &str, platform: &str) -> String {
    format!("Release {tag} has no {kind} for this kind of computer ({platform}). {NOT_FOR_THIS_COMPUTER}")
}
/// The public half of the release signing key (Ed25519), from `release-key.pub`. A malformed file
/// stops the build.
pub const RELEASE_KEY: [u8; 32] = parse_key(include_bytes!("../release-key.pub"));

/// 64 hex digits, then nothing but line ends (git may check the file out with CR LF).
const fn parse_key(text: &[u8]) -> [u8; 32] {
    const fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => panic!("the release key must be 64 hex digits"),
        }
    }
    assert!(text.len() >= 64, "the release key must be 64 hex digits");
    let mut key = [0; 32];
    let mut i = 0;
    while i < 32 {
        key[i] = digit(text[2 * i]) << 4 | digit(text[2 * i + 1]);
        i += 1;
    }
    let mut end = 64;
    while end < text.len() {
        assert!(matches!(text[end], b'\r' | b'\n'), "the release key must be 64 hex digits");
        end += 1;
    }
    key
}
/// Sane caps: GitHub itself refuses release assets over 2 GiB.
const LIMITS: Limits = Limits {
    files: 5_000,
    file: 2 << 30,
    total: 4 << 30,
};
const API_LIMIT: u64 = 2 * 1024 * 1024;
const MARKER: &str = ".osfr-release.json";
const MARKER_SIGNATURE: &str = ".osfr-release.json.sig";
pub const STAGE: &str = ".update-stage";
const OLD: &str = ".update-old";
const JOURNAL: &str = ".update-journal";

/// Where releases come from. Only GitHub over HTTPS, or literal-loopback HTTP for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseSource {
    /// Returns JSON with the latest release's `tag_name`.
    pub api_url: String,
    /// Assets live at `<download_base>/<tag>/<asset>`.
    pub download_base: String,
    /// The same for entries that name an `upstream` tag. Our signed manifest vouches for the bytes.
    pub upstream_base: String,
    /// Ed25519 key the manifest signature must verify against.
    pub key: [u8; 32],
    /// The kind of computer to take files for (`platform::NAME`).
    pub platform: &'static str,
}

impl Default for ReleaseSource {
    fn default() -> Self {
        Self {
            api_url: format!("https://api.github.com/repos/{REPO}/releases/latest"),
            download_base: format!("https://github.com/{REPO}/releases/download"),
            upstream_base: format!("https://github.com/{UPSTREAM_REPO}/releases/download"),
            key: RELEASE_KEY,
            platform: platform::NAME,
        }
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub tag: String,
    /// False when the installed server already matched the latest release.
    pub installed: bool,
    pub files_downloaded: usize,
    pub bytes_downloaded: u64,
}

/// One path the swap touches: `had` = it exists now (moved aside), `install` = new bytes are staged.
struct Change {
    path: String,
    had: bool,
    install: bool,
}

fn valid_name(text: &str, max: usize) -> bool {
    text.len() <= max
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Exactly `vMAJOR.MINOR.PATCH`, the form of every upstream server release.
fn valid_upstream(tag: &str) -> bool {
    tag.len() <= 32
        && tag
            .strip_prefix('v')
            .and_then(|v| Version::parse(v).ok())
            .is_some_and(|v| v.pre.is_empty() && v.build.is_empty())
}

/// The server's programs, as opposed to its data. Only these may be started on macOS and Linux.
fn runnable(path: &str) -> bool {
    path.strip_prefix("bin/").is_some_and(|name| !name.contains('/'))
}

fn under_state(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == "state" || lower.starts_with("state/")
}

/// Player-owned once present: installed if missing, never overwritten or removed.
fn create_only(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower == "keys"
        || lower.starts_with("keys/")
        || lower.ends_with(".key")
        || lower.ends_with(".pem")
}

fn check(manifest: &Manifest) -> Result<()> {
    for entry in &manifest.files {
        let named = entry.asset.as_deref().is_some_and(|a| valid_name(a, 100));
        if !named || under_state(&entry.path) {
            return Err("Unsafe asset name or protected path in the server manifest.".into());
        }
        if entry.upstream.as_deref().is_some_and(|t| !valid_upstream(t)) {
            return Err("Unsafe upstream tag in the server manifest.".into());
        }
    }
    Ok(())
}

/// `manifest` is exactly what the release key signed.
fn verify(key: &[u8; 32], manifest: &[u8], signature: &[u8]) -> Result<()> {
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| "The manifest signature is malformed.")?;
    VerifyingKey::from_bytes(key)
        .and_then(|key| key.verify_strict(manifest, &Signature::from_bytes(&signature)))
        .map_err(|_| "The download is not signed by the release key.".into())
}

fn attempt<T>(cancel: &AtomicBool, tries: u32, mut run: impl FnMut() -> Result<T>) -> Result<T> {
    for n in 0..tries {
        cancelled(cancel)?;
        match run() {
            Ok(value) => return Ok(value),
            Err(e) if n + 1 == tries => return Err(e),
            Err(_) => backoff(n, cancel)?,
        }
    }
    Err("No attempt was made.".into())
}

/// The latest-release JSON, or `None` while the repository has no published release (HTTP 404).
fn latest_release(api: &Url, cancel: &AtomicBool) -> Result<Option<Vec<u8>>> {
    fetch_optional(api, API_LIMIT, std::time::Duration::from_secs(30), cancel)
        .map_err(|e| e.replace("The asset host", "GitHub"))
}

fn latest_tag(api: &Url, cancel: &AtomicBool) -> Result<Option<String>> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
    }
    let Some(json) = latest_release(api, cancel)? else {
        return Ok(None);
    };
    let latest: Latest = serde_json::from_slice(&json)
        .map_err(|_| "Invalid release information from GitHub.")?;
    if !valid_name(&latest.tag_name, 64) {
        return Err("Unsafe release tag from GitHub.".into());
    }
    Ok(Some(latest.tag_name))
}

/// The installed manifest, if the marker is a real file holding a valid one.
fn installed(server: &Path) -> Option<Manifest> {
    let marker = server.join(MARKER);
    no_link(&marker).ok()?.is_file().then_some(())?;
    parse(&bounded_read(&marker, MANIFEST_LIMIT).ok()?, &LIMITS).ok()
}

/// Whether a manifest is for `platform`: only the one for Windows x64 leaves its name out.
fn is_for(manifest: &Manifest, platform: &str) -> bool {
    manifest.platform.as_deref().unwrap_or(WINDOWS_X64) == platform
}

/// The server files of another install that also serve here, with the list of its release: all but its programs. The
/// check before the first start then downloads only what is missing or different, and drops what the new release
/// dropped. Best effort: without them everything is downloaded.
pub(crate) fn bring_files(from: &Path, to: &Path) -> Result<usize> {
    let Some(release) = installed(from).filter(|_| !to.join(MARKER).exists()) else { return Ok(0) };
    check(&release)?;
    fs::create_dir_all(to).map_err(io_error)?;
    let (from, to) = (root(from)?, root(to)?);
    // The list first: if this is cut off, the check still knows which files are the other release's.
    let marker = bounded_read(&from.join(MARKER), MANIFEST_LIMIT)?;
    fs::write(to.join(MARKER), marker).map_err(io_error)?;
    let mut brought = 0;
    for entry in &release.files {
        if under_state(&entry.path) || create_only(&entry.path) || runnable(&entry.path) || entry.path.ends_with(".exe") {
            continue;
        }
        let (Some(source), None) = (existing(&from, &entry.path)?, existing(&to, &entry.path)?) else { continue };
        let target = target(&to, &entry.path)?;
        fs::create_dir_all(target.parent().ok_or("Missing parent folder.")?).map_err(io_error)?;
        fs::copy(source, target).map_err(io_error)?;
        brought += 1;
    }
    Ok(brought)
}

/// Whether the release in `server` says that its programs are for another kind of computer.
pub(crate) fn for_another_computer(server: &Path) -> bool {
    installed(server).is_some_and(|manifest| !is_for(&manifest, platform::NAME))
}

/// The tag of the installed release if it is from our own line: the marker still carries a
/// signature by `key`. An install made by the upstream launcher has none, or a stale one.
fn installed_ours(server: &Path, key: &[u8; 32]) -> Option<String> {
    let read = |name: &str, limit| {
        let path = server.join(name);
        no_link(&path).ok()?.is_file().then_some(())?;
        bounded_read(&path, limit).ok()
    };
    let raw = read(MARKER, MANIFEST_LIMIT)?;
    verify(key, &raw, &read(MARKER_SIGNATURE, 64)?).ok()?;
    parse(&raw, &LIMITS).ok()?.tag
}

/// `root/relative` if it exists as a real file under real directories; `None` if absent.
/// Never creates anything, so a failed update leaves `server/` as it was.
fn existing(root: &Path, relative: &str) -> Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    let parts: Vec<_> = relative.split('/').collect();
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_error(e)),
        }
        let metadata = no_link(&path)?;
        let unsafe_entry = if index + 1 == parts.len() {
            !metadata.is_file() || hard_link(&path)?
        } else {
            !metadata.is_dir()
        };
        if unsafe_entry {
            return Err("Unsafe file or folder inside the server folder.".into());
        }
    }
    Ok(Some(path))
}

fn shift(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().ok_or("Missing parent folder.")?).map_err(io_error)?;
    fs::rename(from, to).map_err(io_error)
}

/// Put back what a swap moved aside and remove what it added. Idempotent. Tries every path.
fn rollback<'a>(server: &Path, lines: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut result = Ok(());
    for line in lines {
        let Some((kind, path)) = line.split_once(' ') else {
            continue;
        };
        if !valid_path(path) || under_state(path) {
            continue;
        }
        let (live, aside) = (server.join(path), server.join(OLD).join(path));
        let step = match kind {
            "M" if aside.is_file() => fs::rename(&aside, &live),
            "A" if live.is_file() => fs::remove_file(&live),
            _ => Ok(()),
        };
        if step.is_err() {
            result = Err("Could not fully restore the previous server files.".to_owned());
        }
    }
    result
}

fn clean(server: &Path, stage: bool) {
    let _ = fs::remove_file(server.join(JOURNAL));
    let _ = fs::remove_dir_all(server.join(OLD));
    if stage {
        let _ = fs::remove_dir_all(server.join(STAGE));
    }
}

/// A crash can leave a swap half done: roll it back, or just clean up if it had committed
/// (the marker already names the journal's tag).
fn recover(server: &Path) -> Result<()> {
    let Ok(text) = fs::read_to_string(server.join(JOURNAL)) else {
        return Ok(());
    };
    let mut lines = text.lines();
    let tag = lines.next().unwrap_or("");
    if installed(server).and_then(|m| m.tag).as_deref() != Some(tag) {
        rollback(server, lines)?;
    }
    clean(server, true);
    Ok(())
}

/// Move the staged files in and the replaced ones aside, then write the marker last.
/// Any failure rolls everything back; a crash is rolled back by [`recover`].
fn swap(
    server: &Path,
    changes: &[Change],
    tag: &str,
    manifest: &[u8],
    signature: &[u8],
) -> Result<()> {
    let (stage, old) = (server.join(STAGE), server.join(OLD));
    let _ = fs::remove_dir_all(&old);
    let lines: Vec<String> = changes
        .iter()
        .map(|c| format!("{} {}", if c.had { 'M' } else { 'A' }, c.path))
        .collect();
    let mut journal = File::create(server.join(JOURNAL)).map_err(io_error)?;
    journal
        .write_all(format!("{tag}\n{}\n", lines.join("\n")).as_bytes())
        .and_then(|_| journal.sync_all())
        .map_err(io_error)?;
    drop(journal);
    let temp = server.join(".update-marker");
    let moved = (|| {
        for c in changes {
            if c.had {
                shift(&server.join(&c.path), &old.join(&c.path))?;
            }
            if c.install {
                shift(&stage.join(&c.path), &server.join(&c.path))?;
            }
        }
        fs::write(&temp, manifest).map_err(io_error)?;
        fs::rename(&temp, server.join(MARKER)).map_err(io_error)
    })();
    if let Err(e) = moved {
        let _ = fs::remove_file(&temp);
        rollback(server, lines.iter().map(String::as_str))?;
        clean(server, true);
        return Err(e);
    }
    // The marker above committed the swap. Without this file the next check only installs again.
    if fs::write(&temp, signature).is_ok() {
        let _ = fs::rename(&temp, server.join(MARKER_SIGNATURE));
    }
    clean(server, true);
    Ok(())
}

/// (R) Files at once: most of a release's files are small, and one after another they spend their time waiting.
const AT_ONCE: usize = 8;
/// The game itself downloads: then only one file at a time, or a slow line has nothing left for the game.
pub static GENTLE: AtomicBool = AtomicBool::new(false);
/// (R) An attempt that got this much further was no failure: a large file on a slow line needs several, each goes on
/// where the last one stopped.
const HEADWAY: u64 = 1 << 20;

/// How many attempts in a row have failed now. `kept` is what is on the disk after this one, `best` the most so far:
/// a server that starts at the beginning each time, or sends wrong bytes, gets no further.
fn failed(tries: u32, best: &mut u64, kept: u64) -> u32 {
    let further = kept >= *best + HEADWAY;
    *best = kept.max(*best);
    if further { 1 } else { tries + 1 }
}

/// Download and verify `entries` into `staging`, [`AT_ONCE`] at a time, and return how many files and bytes came.
/// Half of the workers take the largest files first, half the smallest, so that the bytes and the files both move.
fn stage_files(
    staging: &Path,
    mut entries: Vec<&Entry>,
    address: &(dyn Fn(&Entry) -> Result<Url> + Sync),
    cancel: &AtomicBool,
    status: &mut Progress,
    progress: &mut impl FnMut(&Progress),
) -> Result<(usize, u64)> {
    entries.sort_by_key(|entry| entry.size);
    let workers = entries.len().min(AT_ONCE);
    let waiting = Mutex::new(VecDeque::from(entries));
    let (stop, trouble) = (AtomicBool::new(false), Mutex::new(None));
    let (done, files_done) = (AtomicU64::new(0), AtomicUsize::new(0));
    let (files, bytes) = (AtomicUsize::new(0), AtomicU64::new(0));
    let one = |entry: &Entry| -> Result<()> {
        let mut counted = 0;
        // What this file has so far; less than before after a wrong hash.
        let mut count = |now: u64| {
            done.fetch_add(now.wrapping_sub(counted), Ordering::Relaxed); // wraps back
            counted = now;
        };
        if !matches(&target(staging, &entry.path)?, entry, &stop)? {
            let url = address(entry)?;
            let kept = || target(staging, &format!("{}{PART}", entry.path)).ok().and_then(|part| fs::metadata(part).ok()).map_or(0, |part| part.len());
            let (mut tries, mut best) = (0, kept());
            loop {
                let mut came = 0;
                let result = download(staging, entry, &url, &stop, &mut count, &mut came);
                bytes.fetch_add(came, Ordering::Relaxed);
                let Err(error) = result else { break };
                tries = failed(tries, &mut best, kept());
                if tries >= 3 {
                    return Err(error);
                }
                backoff(tries + 2, &stop)?; // 0.8 s, then 1.6 s: GitHub refuses who asks too often
            }
            files.fetch_add(1, Ordering::Relaxed);
        }
        if runnable(&entry.path) {
            platform::make_runnable(&target(staging, &entry.path)?).map_err(io_error)?;
        }
        count(entry.size);
        files_done.fetch_add(1, Ordering::Relaxed);
        Ok(())
    };
    let work = |worker: usize| {
        while !stop.load(Ordering::Relaxed) {
            if worker > 0 && GENTLE.load(Ordering::Relaxed) && waiting.lock().is_ok_and(|all| !all.is_empty()) {
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            let next = waiting.lock().ok().and_then(|mut all| if worker % 2 == 0 { all.pop_back() } else { all.pop_front() });
            let Some(entry) = next else { return };
            if let Err(error) = one(entry) {
                if let Ok(mut trouble) = trouble.lock() {
                    trouble.get_or_insert(error); // the others then end because of `stop`
                }
                stop.store(true, Ordering::Relaxed);
            }
        }
    };
    std::thread::scope(|scope| {
        let running: Vec<_> = (0..workers).map(|n| scope.spawn(move || work(n))).collect();
        loop {
            let ended = running.iter().all(|worker| worker.is_finished());
            if cancel.load(Ordering::Relaxed) {
                stop.store(true, Ordering::Relaxed);
            }
            status.phase = "Downloading";
            status.bytes_done = done.load(Ordering::Relaxed);
            status.files_done = files_done.load(Ordering::Relaxed);
            progress(status);
            if ended {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
    cancelled(cancel)?;
    match trouble.into_inner() {
        Ok(None) if status.files_done == status.files_total => Ok((files.into_inner(), bytes.into_inner())),
        Ok(Some(error)) => Err(error),
        _ => Err("The download stopped. Try again.".into()),
    }
}

/// Check GitHub for the latest release and bring `server` up to it. `force` re-verifies every
/// file even when the installed tag is current (repair). All-or-nothing: files are staged and
/// verified first, then swapped in; any failure leaves the previous `server/` as it was.
/// An installed release of ours is never replaced by an older one, whatever GitHub answers: old
/// releases stay validly signed. Upstream's versions (v0.1.x) are another line and always give way.
pub fn sync(
    server: &Path,
    source: &ReleaseSource,
    force: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&Progress),
) -> Result<Outcome> {
    cancelled(cancel)?;
    let api = Url::release(&source.api_url)?;
    let base = source.download_base.trim_end_matches('/');
    let upstream = source.upstream_base.trim_end_matches('/');
    for base in [base, upstream] {
        Url::release(&format!("{base}/"))?; // the bases must obey the same host rules
    }
    let mut status = Progress {
        phase: "Checking",
        ..Default::default()
    };
    progress(&status);
    if server.is_dir() {
        recover(server)?;
    }
    let current = |tag| Outcome {
        tag,
        installed: false,
        files_downloaded: 0,
        bytes_downloaded: 0,
    };
    let latest = attempt(cancel, 1, || latest_tag(&api, cancel))?;
    let previous = installed(server);
    // The same release for another kind of computer (a folder that was moved) is installed anew.
    let fits = previous.as_ref().is_some_and(|manifest| is_for(manifest, source.platform));
    let Some(tag) = latest else {
        // Nothing to update to is not an error for an installed server.
        return match previous.and_then(|m| m.tag) {
            Some(tag) if !force && fits => Ok(current(tag)),
            _ => Err("This project has not published a server release yet.".into()),
        };
    };
    if let Some(ours) = installed_ours(server, &source.key) {
        if ours == tag {
            if !force && fits {
                return Ok(current(tag));
            }
        } else if Version::parse(ours.trim_start_matches('v')).is_ok() && !newer(&tag, &ours) {
            return Err(format!("GitHub offered {tag}, which is not newer than {ours}."));
        }
    }
    status.phase = "Update available";
    progress(&status);
    let (manifest, raw, signature) = signed_manifest(source, "server", &tag, &LIMITS, cancel)?;
    check(&manifest)?;

    // Pass 1: what differs. Read-only on server/; every installed path is validated here.
    fs::create_dir_all(server).map_err(io_error)?;
    let live = root(server)?;
    status.phase = "Verifying";
    let mut wanted: Vec<(&Entry, bool)> = Vec::new();
    for entry in &manifest.files {
        cancelled(cancel)?;
        status.current_file = entry.path.clone();
        progress(&status);
        let have = existing(&live, &entry.path)?;
        let current = match &have {
            Some(path) => create_only(&entry.path) || matches(path, entry, cancel)?,
            None => false,
        };
        if !current {
            wanted.push((entry, have.is_some()));
        }
    }
    status.files_total = wanted.len();
    status.bytes_total = wanted.iter().map(|(e, _)| e.size).sum();

    // Pass 2: download and verify into the staging folder (resumable, reused when still valid).
    let stage = server.join(STAGE);
    fs::create_dir_all(&stage).map_err(io_error)?;
    let staging = root(&stage)?;
    let entries: Vec<&Entry> = wanted.iter().map(|(entry, _)| *entry).collect();
    let address = |entry: &Entry| {
        let asset = entry.asset.as_deref().unwrap_or_default();
        Url::release(&match &entry.upstream {
            Some(tag) => format!("{upstream}/{tag}/{asset}"),
            None => format!("{base}/{tag}/{asset}"),
        })
    };
    let (files, bytes) = stage_files(&staging, entries, &address, cancel, &mut status, &mut progress)?;

    // Pass 3: swap. Files the previous release shipped and this one dropped are moved aside too.
    let mut changes: Vec<Change> = wanted
        .iter()
        .map(|(e, had)| Change {
            path: e.path.clone(),
            had: *had,
            install: true,
        })
        .collect();
    if let Some(previous) = &previous {
        let kept: BTreeSet<_> = manifest
            .files
            .iter()
            .map(|e| e.path.to_ascii_lowercase())
            .collect();
        for e in &previous.files {
            let protected = under_state(&e.path) || create_only(&e.path);
            if !protected
                && !kept.contains(&e.path.to_ascii_lowercase())
                && existing(&live, &e.path)?.is_some()
            {
                changes.push(Change {
                    path: e.path.clone(),
                    had: true,
                    install: false,
                });
            }
        }
    }
    cancelled(cancel)?;
    status.phase = "Installing";
    status.current_file.clear();
    progress(&status);
    swap(server, &changes, &tag, &raw, &signature)?;
    status.phase = "Ready";
    progress(&status);
    Ok(Outcome {
        tag,
        installed: true,
        files_downloaded: files,
        bytes_downloaded: bytes,
    })
}

/// A82 (owner 2026-12-02): the launcher updates itself when the player accepts the popup. Its
/// releases carry `launcher-manifest.json` ([`manifest_name`]), signed with the same release key as
/// the server's and naming one file, the program for that kind of computer. Nothing downloaded runs until that signature and the exe's size and
/// SHA-256 check out.
pub const LAUNCHER_REPO: &str = REPO;
const LAUNCHER_EXE: &str = if cfg!(windows) { "osfr-launcher.exe" } else { "osfr-launcher" };
const PREVIOUS_PREFIX: &str = "previous-for-";
const LAUNCHER_LIMITS: Limits = Limits {
    files: 1,
    file: 256 << 20,
    total: 256 << 20,
};

impl ReleaseSource {
    /// The launcher's own releases.
    pub fn launcher() -> Self {
        Self {
            api_url: format!("https://api.github.com/repos/{LAUNCHER_REPO}/releases/latest"),
            download_base: format!("https://github.com/{LAUNCHER_REPO}/releases/download"),
            ..Self::default()
        }
    }
}

/// Only stable SemVer releases are offered. Git tags may have one `v` prefix;
/// build metadata identifies bytes but does not change version precedence.
fn newer(tag: &str, current: &str) -> bool {
    let parse = |s: &str| Version::parse(s.strip_prefix('v').unwrap_or(s));
    tag.len() <= 64
        && matches!((parse(tag), parse(current)), (Ok(new), Ok(old))
            if new.pre.is_empty() && new.cmp_precedence(&old).is_gt())
}

/// The tag and notes from the *same* latest-release response. Checking never downloads an asset.
pub fn launcher_offer(
    source: &ReleaseSource,
    current: &str,
    cancel: &AtomicBool,
) -> Result<Option<(String, String)>> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
        body: Option<String>,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
    }
    cancelled(cancel)?;
    let api = Url::release(&source.api_url)?;
    let Some(json) = latest_release(&api, cancel)? else {
        return Ok(None);
    };
    let latest: Latest = serde_json::from_slice(&json)
        .map_err(|_| "Invalid launcher release information from GitHub.")?;
    if latest.draft || latest.prerelease || !newer(&latest.tag_name, current) {
        return Ok(None);
    }
    // Windows x64 is in every release; another build may come later, or never.
    let manifest = manifest_name("launcher", source.platform);
    if source.platform != WINDOWS_X64 && !latest.assets.iter().any(|asset| asset.name == manifest) {
        return Err(not_published("launcher", &latest.tag_name, source.platform));
    }
    Ok(Some((latest.tag_name, latest.body.unwrap_or_default())))
}

/// The latest launcher release's tag when it is newer than `current` (this build's version).
pub fn newer_launcher(
    source: &ReleaseSource,
    current: &str,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    Ok(launcher_offer(source, current, cancel)?.map(|(tag, _)| tag))
}

/// Install the signed launcher at `exe`. Keep the returned transaction until
/// [`LauncherUpdate::restart`]; dropping it without restarting restores the previous image.
pub fn update_launcher(
    source: &ReleaseSource,
    tag: &str,
    current: &str,
    exe: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&Progress),
) -> Result<LauncherUpdate> {
    if !newer(tag, current) {
        return Err("That launcher release is not newer than this one.".into());
    }
    let base = source.download_base.trim_end_matches('/');
    let mut status = Progress {
        phase: "Checking",
        ..Default::default()
    };
    progress(&status);
    let (manifest, ..) = signed_manifest(source, "launcher", tag, &LAUNCHER_LIMITS, cancel)?;
    let [entry]: [Entry; 1] = manifest.files.try_into()
        .map_err(|_| "The launcher manifest must name only the launcher.")?;
    let asset = entry.asset.as_deref().filter(|a| valid_name(a, 100));
    let (Some(asset), LAUNCHER_EXE, None) = (asset, entry.path.as_str(), &entry.upstream) else {
        return Err("The launcher manifest must name only the launcher.".into());
    };
    if entry.size == 0 {
        return Err("The launcher manifest names an empty executable.".into());
    }
    let url = Url::release(&format!("{base}/{tag}/{asset}"))?;
    let folder = root(exe.parent().ok_or("The launcher has no folder.")?)?;
    let exe = folder.join(exe.file_name().ok_or("The launcher has no file name.")?);
    writable_launcher(&exe)?;
    let mut stage = LauncherStage::open(&exe, true)?;
    if stage.has_backup()? {
        return Err("A previous launcher update still has its backup. Restart the launcher before updating again.".into());
    }
    let staged = target(&stage.dir, LAUNCHER_EXE)?;
    target(&stage.dir, &format!("{LAUNCHER_EXE}.osfr-part"))?;
    if !matches(&staged, &entry, cancel)? {
        stage.downloading = true;
        status.phase = "Downloading";
        status.files_total = 1;
        status.bytes_total = entry.size;
        status.current_file = entry.path.clone();
        progress(&status);
        let mut bytes = 0;
        attempt(cancel, 3, || {
            root(&stage.dir)?;
            download(
                &stage.dir,
                &entry,
                &url,
                cancel,
                |received| {
                    status.bytes_done = received;
                    progress(&status);
                },
                &mut bytes,
            )
        })?;
        // Recheck the paths after progress callbacks and before moving the running image.
        root(&stage.dir)?;
        if !matches(&target(&stage.dir, LAUNCHER_EXE)?, &entry, cancel)? {
            return Err("The downloaded launcher failed its check.".into());
        }
    }
    platform::make_runnable(&staged).map_err(io_error)?;
    writable_launcher(&exe)?;
    cancelled(cancel)?;
    let previous = format!("{PREVIOUS_PREFIX}{}.exe", entry.sha256.to_ascii_lowercase());
    let backup = target(&stage.dir, &previous)?;
    if backup.try_exists().map_err(io_error)? {
        return Err("The launcher update backup is already in use.".into());
    }
    if let Err(error) = set_aside(&exe, &backup) {
        return Err(if crate::disk_full(&error) { crate::DISK_FULL.into() } else {
            "Could not move the current launcher. Close other copies and check folder permissions.".into()
        });
    }
    let mut update = LauncherUpdate { exe, stage, entry, previous, pending: true };
    if fs::rename(staged, &update.exe).is_err() {
        return Err(update.undo("Could not install the verified launcher."));
    }
    #[cfg(unix)]
    if let Some(folder) = update.exe.parent().and_then(|folder| File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
    update.stage.downloading = false; // both staged names were moved, not ours to unlink now
    Ok(update)
}

/// Windows cannot replace a program that runs, only move it away. If the power goes in the moment before the new one
/// is at its place, the old one is in the update folder beside it.
#[cfg(windows)]
fn set_aside(exe: &Path, backup: &Path) -> std::io::Result<()> {
    fs::rename(exe, backup)
}

/// Elsewhere the new launcher takes the place in one step, so the old one is only copied.
#[cfg(unix)]
fn set_aside(exe: &Path, backup: &Path) -> std::io::Result<()> {
    let copied = fs::copy(exe, backup).and_then(|_| File::open(backup)?.sync_all());
    copied.inspect_err(|_| drop(fs::remove_file(backup)))
}

fn writable_launcher(exe: &Path) -> Result<()> {
    let meta = no_link(exe)?;
    if !meta.is_file() || meta.permissions().readonly() || hard_link(exe)? {
        return Err("The launcher must be a writable, ordinary file. Check its folder permissions.".into());
    }
    Ok(())
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Held while an update is under way. On error: what happened, and whether another launcher has it.
#[cfg(windows)]
type Lock = File;
#[cfg(windows)]
fn lock_file(path: &Path) -> std::result::Result<Lock, (std::io::Error, bool)> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new().write(true).create_new(true).share_mode(0)
        .custom_flags(0x0400_0000) // FILE_FLAG_DELETE_ON_CLOSE
        .open(path)
        .map_err(|e| { let taken = matches!(e.raw_os_error(), Some(32 | 80 | 183)); (e, taken) })
}

/// The system lets go of the lock with its process; a file left behind by a crash means nothing.
#[cfg(unix)]
struct Lock(PathBuf, #[expect(dead_code, reason = "holds the lock")] File);
#[cfg(unix)]
fn lock_file(path: &Path) -> std::result::Result<Lock, (std::io::Error, bool)> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let failed = |e| (e, false);
    let file = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW).open(path).map_err(failed)?;
    if let Err(e) = file.try_lock() {
        let taken = matches!(e, fs::TryLockError::WouldBlock);
        return Err((e.into(), taken));
    }
    // Its last owner may have removed the file between our open and our lock.
    if file.metadata().map_err(failed)?.nlink() != 1 {
        return Err((std::io::Error::other("the lock changed hands"), true));
    }
    Ok(Lock(path.to_owned(), file))
}
#[cfg(unix)]
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0); // while it is still locked
    }
}

// Windows cannot overwrite a running image. Keep the old image in a directory reserved for
// this particular executable, on the same volume. Never use the user's `<exe>.old` or recursively
// remove anything. The exclusive, create-new lock vanishes on *handle close*, even after a crash.
struct LauncherStage {
    dir: PathBuf,
    _lock: Lock,
    downloading: bool,
}

impl LauncherStage {
    fn open(exe: &Path, create: bool) -> Result<Self> {
        root(exe.parent().ok_or("The launcher has no folder.")?)?;
        let lock_path = sibling(exe, ".osfr-update.lock");
        // The replacement's startup cleanup may race its parent returning from spawn().
        // Wait for that lock only; an installer must not queue behind another installer.
        let mut retries = if create { 0 } else { 9 };
        let lock = loop {
            match lock_file(&lock_path) {
                Ok(file) => break file,
                Err((_, true)) if retries > 0 => {
                    retries -= 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(_) => return Err("Cannot reserve the launcher update. Close other copies and check folder permissions.".into()),
            }
        };
        let dir = sibling(exe, ".osfr-update");
        if create {
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                result => result.map_err(io_error)?,
            }
        }
        Ok(Self { dir: root(&dir)?, _lock: lock, downloading: false })
    }

    fn has_backup(&self) -> Result<bool> {
        for item in fs::read_dir(&self.dir).map_err(io_error)? {
            if item.map_err(io_error)?.file_name().to_string_lossy().starts_with(PREVIOUS_PREFIX) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Drop for LauncherStage {
    fn drop(&mut self) {
        if root(&self.dir).is_err() {
            return;
        }
        if self.downloading {
            for name in [LAUNCHER_EXE, &format!("{LAUNCHER_EXE}.osfr-part")] {
                if let Ok(path) = target(&self.dir, name) {
                    let _ = fs::remove_file(path);
                }
            }
        }
        let _ = fs::remove_dir(&self.dir); // only when empty
    }
}

#[must_use = "call restart to commit the launcher update"]
pub struct LauncherUpdate {
    exe: PathBuf,
    stage: LauncherStage,
    previous: String,
    entry: Entry,
    pending: bool,
}

impl LauncherUpdate {
    /// Spawn the verified replacement at the original path. Spawn failure restores the old
    /// launcher without closing this process. On success the caller may close its own window.
    pub fn restart(mut self) -> Result<std::process::Child> {
        let launch = || {
            root(&self.stage.dir)?;
            writable_launcher(&self.exe)?;
            if !matches(&self.exe, &self.entry, &AtomicBool::new(false))? {
                return Err("The installed launcher changed before restart.".into());
            }
            if !platform::is_program(&self.exe) {
                return Err("The new launcher is not a program for this computer.".into());
            }
            let mut command = std::process::Command::new(&self.exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for console builds; ignored by GUI apps
            }
            command.spawn()
                .map_err(|e| format!("The new launcher did not start: {e}"))
        };
        match launch() {
            Ok(child) => {
                self.pending = false;
                Ok(child)
            }
            Err(e) => Err(self.undo(&e)),
        }
    }

    fn restore(&mut self) -> Result<()> {
        self.pending = false;
        root(&self.stage.dir)?;
        let backup = target(&self.stage.dir, &self.previous)?;
        // If install failed before the second rename there is no destination yet. Otherwise
        // overwrite only our own verified image, not a file/link put there since the swap.
        match fs::symlink_metadata(&self.exe) {
            // It never left its place.
            Ok(_) if hash_of(&self.exe).is_some_and(|hash| hash_of(&backup) == Some(hash)) => {
                return fs::remove_file(backup).map_err(io_error);
            }
            Ok(_) => {
                writable_launcher(&self.exe)?;
                if !matches(&self.exe, &self.entry, &AtomicBool::new(false))? {
                    return Err("The launcher was changed by another program.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(io_error(e)),
        }
        fs::rename(backup, &self.exe).map_err(io_error)
    }

    fn undo(&mut self, reason: &str) -> String {
        if self.restore().is_ok() {
            format!("{reason} The original launcher was restored.")
        } else {
            format!("{reason} Could not restore automatically. Look for {} in the folder ending in .osfr-update beside the launcher.", self.previous)
        }
    }
}

impl Drop for LauncherUpdate {
    fn drop(&mut self) {
        if self.pending && self.restore().is_err() {
            log::error!("Could not restore the previous launcher from its update folder.");
        }
    }
}

fn hash_of(file: &Path) -> Option<String> {
    hash_reader(File::open(file).ok()?, &AtomicBool::new(false)).ok()
}

/// On startup remove only the dedicated backup for the exact installed bytes, or one that is this very launcher (an
/// update that was cut off before the new one took the place), never a sibling `.old` or an unverified link. If the previous process still has its image open, retry briefly;
/// a persistent sharing violation leaves the backup for a later startup.
pub fn remove_old_launcher(exe: &Path) {
    if !sibling(exe, ".osfr-update").is_dir() {
        return;
    }
    let Ok(stage) = LauncherStage::open(exe, false) else { return };
    if stage.has_backup() != Ok(true) || !no_link(exe).is_ok_and(|m| m.is_file()) {
        return;
    }
    let Some(hash) = hash_of(exe) else { return };
    let mut previous = format!("{PREVIOUS_PREFIX}{hash}.exe");
    if !stage.dir.join(&previous).exists() {
        let Ok(files) = fs::read_dir(&stage.dir) else { return };
        let same = files.flatten().find(|file| {
            file.file_name().to_string_lossy().starts_with(PREVIOUS_PREFIX)
                && no_link(&file.path()).is_ok_and(|found| found.is_file())
                && hash_of(&file.path()).as_ref() == Some(&hash)
        });
        let Some(name) = same.and_then(|file| file.file_name().into_string().ok()) else { return };
        previous = name;
    }
    for attempt in 0..10 {
        if root(&stage.dir).is_err() { return }
        let Ok(path) = target(&stage.dir, &previous) else { return };
        match fs::remove_file(path) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) && attempt < 9 =>
                std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => return,
        }
    }
}

/// Written by `packaging/licenses.py`: the licence texts of what is in this program.
const LICENSES: &[u8] = include_bytes!("../../packaging/licenses/THIRD-PARTY-LICENSES-launcher.txt");

/// A self-update replaces only the program. Put this version's licence texts beside it, but only in the
/// folder that our packages run the launcher from: never in a Mac app, which is signed, and never among
/// a player's downloads, where a file of that name may be theirs.
pub fn refresh_licenses(exe: &Path) {
    let own = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|folder| Path::new(&folder).join("Programs/Free Realms Revival")) // packaging/windows/launcher.wxs
    } else {
        platform::install_home().map(|folder| folder.join("launcher")) // packaging/common/start.sh
    };
    if let Some(own) = own {
        refresh_licenses_in(exe, &own);
    }
}

fn refresh_licenses_in(exe: &Path, own: &Path) {
    let Some(folder) = exe.parent().and_then(|folder| folder.canonicalize().ok()) else { return };
    let linked = !fs::symlink_metadata(own).is_ok_and(|found| found.is_dir());
    if linked || own.canonicalize().ok().as_ref() != Some(&folder) {
        return;
    }
    let file = folder.join("THIRD-PARTY-LICENSES.txt");
    let there = match fs::symlink_metadata(&file) {
        Ok(found) => found.is_file(), // no link
        // An uninstaller that did not bring the file would leave it, and its folder, behind.
        Err(error) => !cfg!(windows) && error.kind() == std::io::ErrorKind::NotFound,
    };
    if there && fs::read(&file).ok().as_deref() != Some(LICENSES) {
        // A new file in its place, so that no link is followed. A folder that cannot be written keeps the old text.
        let new = folder.join("THIRD-PARTY-LICENSES.txt.new");
        let _ = fs::remove_file(&new);
        let written = OpenOptions::new().write(true).create_new(true).open(&new).and_then(|mut file| file.write_all(LICENSES));
        if written.and_then(|()| fs::rename(&new, file)).is_err() {
            let _ = fs::remove_file(new);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licence_texts_are_renewed_only_in_the_launchers_own_folder() {
        let top = std::env::temp_dir().join(format!("osfr-licences-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let [own, downloads, app] = ["own", "Downloads", "Free Realms.app/Contents/MacOS"].map(|name| top.join(name));
        let text = |folder: &Path| fs::read(folder.join("THIRD-PARTY-LICENSES.txt")).ok();
        for folder in [&own, &downloads, &app] {
            fs::create_dir_all(folder).unwrap();
            refresh_licenses_in(&folder.join("osfr-launcher"), &own);
            assert_eq!(text(folder).is_some(), folder == &own && !cfg!(windows));
            fs::write(folder.join("THIRD-PARTY-LICENSES.txt"), "old").unwrap();
            refresh_licenses_in(&folder.join("osfr-launcher"), &own);
            assert_eq!(text(folder).as_deref(), Some(if folder == &own { LICENSES } else { b"old" }));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let (theirs, file) = (top.join("theirs"), own.join("THIRD-PARTY-LICENSES.txt"));
            fs::write(&theirs, "theirs").unwrap();
            for linked in [&theirs, &top.join("missing")] {
                fs::remove_file(&file).unwrap();
                symlink(linked, &file).unwrap();
                refresh_licenses_in(&own.join("osfr-launcher"), &own);
                assert!(fs::symlink_metadata(&file).unwrap().is_symlink() && !top.join("missing").exists());
            }
            fs::remove_file(&file).unwrap();
            fs::hard_link(&theirs, &file).unwrap();
            refresh_licenses_in(&own.join("osfr-launcher"), &own);
            assert_eq!((text(&own).as_deref(), fs::read(&theirs).unwrap()), (Some(LICENSES), b"theirs".to_vec()));
            // The launcher's folder itself leads to the downloads.
            let led = top.join("led");
            symlink(&downloads, &led).unwrap();
            refresh_licenses_in(&led.join("osfr-launcher"), &led);
            assert_eq!(text(&downloads).as_deref(), Some(&b"old"[..]));
        }
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn only_an_attempt_that_gets_further_is_no_failure() {
        let (mut best, mut tries) = (0, 0);
        for part in 1..50 {
            tries = failed(tries, &mut best, part * HEADWAY);
            assert_eq!(tries, 1, "a slow line gets there");
        }
        // The same half again and again, then nothing after a wrong hash.
        assert_eq!(failed(tries, &mut best, 30 * HEADWAY), 2);
        assert_eq!(failed(2, &mut best, 0), 3);
        assert_eq!(best, 49 * HEADWAY);
    }

    #[test]
    fn the_release_key_file_is_read_with_any_line_end() {
        let hex = "c4dd20fdfb120790944658eca11cb35d53ddfa0e72f79767af4ebb30969c360e";
        for end in ["", "\n", "\r\n"] {
            assert_eq!(parse_key(format!("{hex}{end}").as_bytes()), RELEASE_KEY);
        }
        assert_eq!(parse_key(hex.to_uppercase().as_bytes()), RELEASE_KEY);
        assert_eq!((RELEASE_KEY[0], RELEASE_KEY[31]), (0xc4, 0x0e));
        VerifyingKey::from_bytes(&RELEASE_KEY).expect("a usable Ed25519 key");
        for bad in [&hex[..63], &format!("{hex}0"), &format!("{hex}\n0"), &hex.replace('c', "g")] {
            assert!(std::panic::catch_unwind(|| parse_key(bad.as_bytes())).is_err(), "{bad}");
        }
    }

    #[test]
    fn both_updates_come_from_our_repository() {
        for source in [ReleaseSource::default(), ReleaseSource::launcher()] {
            assert_eq!(
                source.api_url,
                "https://api.github.com/repos/Thomasc33/free-realms-revival/releases/latest"
            );
            assert_eq!(source.key, RELEASE_KEY);
        }
    }

    /// Cross-check for `packaging/sign_release.py`, run by its tests: every
    /// `<name>`/`<name>.sig` pair must pass the checks a player's launcher makes.
    #[test]
    #[ignore = "run by packaging/test_sign_release.py"]
    fn signed_release_files_are_accepted() {
        let dir = PathBuf::from(std::env::var_os("OSFR_SIGNED_DIR").unwrap());
        let key = parse_key(&fs::read(dir.join("release-key.pub")).unwrap());
        let read = |name: &str| {
            let bytes = fs::read(dir.join(name)).unwrap();
            verify(&key, &bytes, &fs::read(dir.join(format!("{name}.sig"))).unwrap()).unwrap();
            bytes
        };
        let tag = std::env::var("OSFR_SIGNED_TAG").unwrap();
        let server = parse(&read("server-manifest.json"), &LIMITS).unwrap();
        assert_eq!(server.tag.as_deref(), Some(tag.as_str()));
        check(&server).unwrap();
        let launcher = parse(&read("launcher-manifest.json"), &LAUNCHER_LIMITS).unwrap();
        assert_eq!(launcher.tag.as_deref(), Some(tag.as_str()));
        assert_eq!(launcher.files[0].path, "osfr-launcher.exe");
        read("SHA256SUMS.txt");
        // The test release has a launcher and a server for every other kind of computer.
        for platform in ["windows-arm64", "macos-arm64", "macos-x64", "linux-x64", "linux-arm64"] {
            let ending = if platform.starts_with("windows") { ".exe" } else { "" };
            for (kind, limits, program) in
                [("server", &LIMITS, "bin/osfr-account"), ("launcher", &LAUNCHER_LIMITS, "osfr-launcher")]
            {
                let manifest = parse(&read(&manifest_name(kind, platform)), limits).unwrap();
                assert_eq!(manifest.platform.as_deref(), Some(platform));
                assert_eq!(manifest.tag.as_deref(), Some(tag.as_str()));
                check(&manifest).unwrap();
                assert!(manifest.files.iter().any(|file| file.path == format!("{program}{ending}")));
            }
        }
    }

    /// Live check, run by hand (`cargo test -- --ignored live_github`): real TLS to api.github.com,
    /// the github.com download redirect to GitHub's CDN, and the host allow-list, on a public repo.
    #[test]
    #[ignore = "needs network"]
    fn live_github_https_and_redirect() {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
            assets: Vec<Asset>,
        }
        #[derive(Deserialize)]
        struct Asset {
            name: String,
            size: u64,
        }
        let cancel = AtomicBool::new(false);
        let repo = "BurntSushi/ripgrep";
        let api = Url::release(&format!(
            "https://api.github.com/repos/{repo}/releases/latest"
        ))
        .unwrap();
        let json = fetch_bytes(&api, API_LIMIT, &cancel).unwrap();
        let release: Release = serde_json::from_slice(&json).unwrap();
        let smallest = release.assets.iter().min_by_key(|a| a.size).unwrap();
        let url = Url::release(&format!(
            "https://github.com/{repo}/releases/download/{}/{}",
            release.tag_name, smallest.name
        ))
        .unwrap();
        let bytes = fetch_bytes(&url, 1 << 20, &cancel).unwrap();
        assert_eq!(bytes.len() as u64, smallest.size);
    }
}

/// One line of the Play tab's news panel (redesign 2026-10-30).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewsItem {
    pub title: String,
    /// One line from the release notes for the news card.
    pub headline: String,
    /// The full release notes (GitHub markdown) for the notes window.
    pub body: String,
    pub date: String,
    pub url: String,
}

/// This project's latest releases, newest first, as news for the Play tab. No releases yet is an
/// empty list. Uses the same GitHub-only HTTPS rules as the server download.
pub fn fetch_news(limit: usize) -> Result<Vec<NewsItem>> {
    let cancel = AtomicBool::new(false);
    let url = Url::release_list(&format!("https://api.github.com/repos/{REPO}/releases"), 8)?;
    let mut items = news_items(&fetch_bytes(&url, 4 << 20, &cancel)?)?;
    items.sort_by(|a, b| b.date.cmp(&a.date));
    items.truncate(limit);
    Ok(items)
}

fn news_items(body: &[u8]) -> Result<Vec<NewsItem>> {
    // `releases/latest` answers one object (lists come chunked, which downloads refuse); both parse.
    let list = match serde_json::from_slice(body)
        .map_err(|_| "GitHub sent unreadable release news.".to_owned())?
    {
        serde_json::Value::Array(list) => list,
        one => vec![one],
    };
    Ok(list
        .iter()
        // The release that counts players (docs/Player-Count.md) is a prerelease, and no news.
        .filter(|r| ["draft", "prerelease"].iter().all(|k| r.get(k).and_then(|v| v.as_bool()) != Some(true)))
        .map(|r| {
            let text = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
            // A release named after its bare tag still says whose it is.
            let title = match (text("name"), text("tag_name")) {
                (name, tag) if name.is_empty() || name == tag => format!("Free Realms Revival {tag}"),
                (name, _) => name,
            };
            let url = text("html_url");
            NewsItem {
                title,
                headline: headline(&text("body")),
                body: text("body"),
                date: text("published_at").chars().take(10).collect(),
                url: if url.starts_with("https://github.com/") {
                    url
                } else {
                    String::new()
                },
            }
        })
        .collect())
}

/// A news headline from release notes: a `## New: X` heading's X, else the first bullet's name under a
/// `## New ...` heading, else the first sentence, without markdown marks.
fn headline(body: &str) -> String {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let new = lines.iter().position(|l| l.starts_with("## New"));
    let from_new = new.and_then(|i| match lines[i].strip_prefix("## New: ") {
        Some(heading) => Some(heading.to_owned()),
        None => lines[i + 1..]
            .iter()
            .take_while(|l| !l.starts_with("## "))
            .find_map(|l| l.strip_prefix("- "))
            .map(|bullet| bullet.split(": ").next().unwrap_or(bullet).to_owned()),
    });
    let line = from_new.unwrap_or_else(|| {
        let text = body.replace("**", "").replace("Early preview.", "");
        let text = text.trim();
        text.split(". ")
            .next()
            .unwrap_or(text)
            .lines()
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_owned()
    });
    let line = line.replace("**", "");
    let line = line.replace('`', "");
    let mut chars = line.trim().chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod news_tests {
    use super::*;

    #[test]
    fn headline_comes_from_the_new_section_else_the_first_sentence() {
        assert_eq!(
            headline("Early preview. Install it.\n\n## New: host on the internet\n\nText."),
            "Host on the internet"
        );
        assert_eq!(
            headline("**Early preview.** A redesigned launcher: art. More here."),
            "A redesigned launcher: art"
        );
        assert_eq!(headline(""), "");
        assert_eq!(
            headline(
                "## How to use\nGet it.\n\n## New since v0.1.2\n- **Opening labels**: the text shows."
            ),
            "Opening labels",
            "a How-to heading is not news; the New section's first bullet is"
        );
    }

    #[test]
    #[ignore = "live request"]
    fn live_public_ip() {
        assert!(!public_ip().unwrap().is_private(), "the lookup sees the public side");
    }

    #[test]
    #[ignore = "live GitHub request"]
    fn live_news_fetch() {
        let t = std::time::Instant::now();
        let news = fetch_news(4);
        println!("{:?} in {:?}", news, t.elapsed());
        assert!(news.is_ok());
    }

    #[test]
    fn a_project_without_releases_has_no_news() {
        assert_eq!(news_items(b"[]").unwrap(), []);
    }

    #[test]
    fn news_lists_published_releases_and_keeps_only_github_links() {
        let body = br#"[{"name":"v0.4.0: our first","tag_name":"v0.4.0","published_at":"2026-10-30T22:00:00Z","html_url":"https://github.com/Thomasc33/free-realms-revival/releases/tag/v0.4.0","draft":false},
            {"name":"","tag_name":"v9","published_at":"2026-10-31T00:00:00Z","html_url":"https://evil.example/x","draft":false},
            {"name":"player-count","published_at":"2026-11-02T00:00:00Z","draft":false,"prerelease":true},
            {"name":"draft","published_at":"2026-11-01T00:00:00Z","draft":true}]"#;
        let items = news_items(body).unwrap();
        assert_eq!(items.len(), 2, "drafts and prereleases are not news");
        assert_eq!(items[0].title, "v0.4.0: our first");
        assert_eq!(items[0].date, "2026-10-30");
        assert_eq!(
            items[1].title, "Free Realms Revival v9",
            "the tag stands in for an empty name"
        );
        assert!(items[1].url.is_empty(), "only github.com links are shown");
    }
}

/// v0.3.2: this PC's public IPv4 as the internet sees it, from a plain-text echo service, for the
/// Host tab's Internet mode (the address friends join and the router forwards to).
pub fn public_ip() -> Result<std::net::Ipv4Addr> {
    let url = Url::parse("https://api.ipify.org/")?;
    let body = fetch_bytes(&url, 64, &AtomicBool::new(false))?;
    std::str::from_utf8(&body)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .ok_or_else(|| "The IP lookup answered something else.".to_owned())
}
