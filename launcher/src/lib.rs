//! Local client preparation and per-server key-pair authentication.

pub mod account_link;
pub mod age;
pub mod assets;
pub mod card_art;
pub mod auth;
pub mod bring;
pub mod character_select;
pub mod client_fixes;
pub mod interface_size;
pub mod client_text;
pub mod directory;
pub mod fill;
pub mod full_assets;
pub mod gm_tools;
pub mod local;
pub mod mods;
pub mod patch;
mod pattern;
pub mod platform;
pub mod player_count;
/// The server's own file: what it keeps of a player report, and how to read it.
#[path = "../../prototype/osfr-tools/src/player_reports/kept.rs"]
pub mod player_reports;
pub mod release;
pub mod reports;
pub mod rules;
pub mod scrub;
pub mod wine;
mod game;
#[cfg(windows)]
mod sandbox;
mod welcome;

/// Handle enrolment commands before opening the UI. `None` leaves ordinary UI
/// arguments to the caller. The only successful output is a public key (hex).
/// The binary's entry-point dispatch is wired by the lead, outside W100's scope.
pub fn key_command<I, S>(args: I) -> Option<Result<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = args.into_iter();
    let command = args.next()?;
    let command = command.as_ref();
    if command != "--new-key" && command != "--print-public-key" {
        return None;
    }
    let profile = match args.next() {
        Some(profile) => profile,
        None => return Some(Err("Key commands require exactly one profile ID.".into())),
    };
    if args.next().is_some() {
        return Some(Err("Key commands require exactly one profile ID.".into()));
    }
    Some(
        match command {
            "--new-key" => auth::new_key(profile.as_ref()),
            _ => auth::print_public_key(profile.as_ref()),
        }
        .map_err(|error| error.to_string()),
    )
}

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::{IpAddr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub use game::{Ending, Game, Protection, UNPROTECTED};

pub type Result<T> = std::result::Result<T, String>;
const LOCALE: [&str; 2] = ["en_us_data.dat", "en_us_data.dir"];
/// The asset server a client without its own manifest streams from: the world (AssetsW_*.pack,
/// geometry and zone music) on first launch, about 2.2 GB, each asset checked against the
/// catalog's CRCs. (R) Plain HTTP, as the original game's asset server. The community server
/// (`osfr.editz.dev`) stopped resolving 2026-12-04; this is the owner's bucket copy of it
/// (`full_assets::ASSETS`), which also answers the client's `?<crc>` requests over HTTP.
pub const COMMUNITY_ASSETS_URL: &str =
    "http://storage.googleapis.com/freerealmsexpanded-assets/assets/v1";
/// L070: Microsoft's DirectX End-User Runtime, which installs the legacy D3DX9 DLLs the client loads.
/// The launcher links to it and never ships the DLL.
pub const DIRECTX_RUNTIME_URL: &str = "https://www.microsoft.com/en-us/download/details.aspx?id=35";

/// L070: FreeRealms.exe (32-bit) needs `d3dx9_31.dll` from the legacy DirectX runtime, which a clean
/// Windows install lacks (the owner's second PC, 2026-10-29). It loads from the client folder or the
/// 32-bit system folder (SysWOW64 on 64-bit Windows).
pub fn directx_missing(client: &Path) -> bool {
    if platform::USES_WINE {
        return false; // Wine has its own
    }
    let windows =
        std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let wow64 = windows.join("SysWOW64");
    let system = if wow64.is_dir() {
        wow64
    } else {
        windows.join("System32")
    };
    ![client, system.as_path()]
        .iter()
        .any(|dir| dir.join("d3dx9_31.dll").is_file())
}

/// This Windows program is running in Wine (the Linux and macOS packages, `packaging/`). Wine's
/// own ntdll exports this name; no Windows does.
#[cfg(windows)]
pub fn on_wine() -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    // SAFETY: both names are NUL terminated; ntdll is loaded in every process and never unloaded.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && !GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_null()
    }
}

#[cfg(not(windows))]
pub fn on_wine() -> bool {
    false
}

/// The system under Wine as it calls itself (`Darwin`, `Linux`), or `None` outside Wine.
#[cfg(windows)]
pub fn wine_host() -> Option<String> {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    type HostVersion = unsafe extern "C" fn(*mut *const c_char, *mut *const c_char);
    // SAFETY: as in `on_wine`. Wine's function has this type and points both at strings that stay.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        let host = GetProcAddress(ntdll, c"wine_get_host_version".as_ptr().cast());
        if ntdll.is_null() || host.is_null() {
            return None;
        }
        let (mut system, mut version) = (std::ptr::null(), std::ptr::null());
        std::mem::transmute::<*mut c_void, HostVersion>(host)(&mut system, &mut version);
        (!system.is_null()).then(|| CStr::from_ptr(system).to_string_lossy().into_owned())
    }
}

#[cfg(not(windows))]
pub fn wine_host() -> Option<String> {
    None
}

const CONFIG_LIMIT: u64 = 1024 * 1024;
const LOCALE_LIMIT: u64 = 64 * 1024 * 1024;

/// (R) Launcher preferences. The default is a size that shows the whole shop; a first start fits it
/// to the screen ([`LaunchSettings::within`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchSettings {
    pub width: u32,
    pub height: u32,
    /// Fill the screen: the game opens its window maximised, which leaves out the taskbar, or the Mac's
    /// menu bar and Dock, whatever the display scale. Width and height are for when it is made smaller.
    pub fill: bool,
}

impl Default for LaunchSettings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            fill: false,
        }
    }
}

impl LaunchSettings {
    /// The default before 0.4.0. The shop's close button is off screen at this size.
    pub const OLD_DEFAULT: Self = Self {
        width: 1024,
        height: 768,
        fill: false,
    };

    /// (R) The largest window a first start asks for, other than the whole screen.
    pub const LARGEST: Self = Self { width: 1600, height: 1000, fill: false };

    /// The first start's choice: the whole screen if it is larger than 1920 x 1080 `pixels`, where the
    /// interface grows with it (`interface_size`); else a window that fits the `room`.
    pub fn first(room: (f32, f32), pixels: (f32, f32)) -> Self {
        Self { fill: pixels.0 > 1920.0 || pixels.1 > 1080.0, ..Self::LARGEST.within(room.0, room.1) }
    }

    /// The room for a window's inside on a screen of this size, in scaled pixels as Windows gives the
    /// game: without its frame and the taskbar.
    pub fn room(width: f32, height: f32) -> (f32, f32) {
        (width - 16.0, height - 88.0)
    }

    /// This size, or what of it fits the room there is for a window's inside. The Mac shrinks a
    /// taller window, and the game then squeezes its picture into it (`platform::window_room`).
    pub fn within(self, width: f32, height: f32) -> Self {
        Self {
            width: self.width.min(width.max(640.0) as u32),
            height: self.height.min(height.max(480.0) as u32),
            ..self
        }
    }

    pub fn validate(self) -> Result<()> {
        // (R) Bound accidental/pathological local settings, not recovered game limits.
        if !(640..=7680).contains(&self.width) || !(480..=4320).contains(&self.height) {
            return Err("Window size must be 640–7680 by 480–4320.".into());
        }
        Ok(())
    }
}

/// W83 implements this boundary: perform per-server key authentication privately
/// and return only its short-lived Session. Never return/log the private key.
pub trait LoginProvider {
    fn session(&mut self, endpoint: &str) -> Result<SessionToken>;
}

/// Intentionally has no Debug/Display implementation: never print bearer values.
pub struct SessionToken(String);

impl SessionToken {
    pub fn new(value: String) -> Result<Self> {
        if value.is_empty()
            || value.len() > 1024
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Login returned an invalid session token.".into());
        }
        Ok(Self(value))
    }
}

/// (R) Explicit local compatibility stub, not authentication. No DNS resolution,
/// enrolment, passwords, private keys, remote access or silent auth fallback.
pub struct LocalLoginStub;

impl LoginProvider for LocalLoginStub {
    fn session(&mut self, endpoint: &str) -> Result<SessionToken> {
        validate_endpoint(endpoint)?;
        let address: SocketAddr = endpoint.parse().map_err(|_| {
            "Login stub permits literal loopback addresses only; remote login awaits W83."
                .to_owned()
        })?;
        if !address.ip().is_loopback() {
            return Err("Remote login is unavailable in this skeleton (W83).".into());
        }
        SessionToken::new("local-session".into())
    }
}

pub fn validate_endpoint(value: &str) -> Result<()> {
    let bad = || "Use host:port, with IPv6 in brackets; port must be 1–65535.".to_owned();
    if value.len() > 261 {
        return Err(bad());
    }
    let port = if let Some(rest) = value.strip_prefix('[') {
        let (host, port) = rest.split_once("]:").ok_or_else(bad)?;
        host.parse::<Ipv6Addr>().map_err(|_| bad())?;
        port
    } else {
        let (host, port) = value.rsplit_once(':').ok_or_else(bad)?;
        if host.parse::<IpAddr>().is_err() {
            if host.is_empty()
                || host.len() > 253
                || !host.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label.as_bytes()[0].is_ascii_alphanumeric()
                        && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err(bad());
            }
        } else if host.contains(':') {
            return Err(bad());
        }
        port
    };
    if port.is_empty()
        || !port.bytes().all(|b| b.is_ascii_digit())
        || port.parse::<u16>().ok().filter(|p| *p != 0).is_none()
    {
        return Err(bad());
    }
    Ok(())
}

/// (R) The game takes 5 GB, a download needs the largest file once more.
pub const DISK_FULL: &str = "The disk is full. Free some space on this computer, then try again. Nothing you already have is lost.";

/// The troubles of a download that a player can do something about.
pub const NO_CONNECTION: &str = "No internet connection, or the download server does not answer. Try again.";
pub const WRONG_CLOCK: &str = "Your computer's date and time may be wrong. Check them and try again.";
pub const NOT_SECURE: &str = "A secure connection was not possible. Check the computer's date and time, and whether this network needs a sign-in.";
pub const TOO_SLOW: &str = "The connection is too slow or was interrupted. Try again.";
pub const TOO_SLOW_RESUMES: &str = "The connection is too slow or was interrupted. Try again; it continues where it stopped.";

pub fn disk_full(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
}

/// A message that ends in the system's own words for a full disk, in ours.
pub fn explained(message: String) -> String {
    let codes: &[&str] = if cfg!(windows) { &["(os error 112)", "(os error 39)"] } else { &["(os error 28)", "(os error 69)", "(os error 122)"] };
    let codes = if cfg!(target_os = "linux") { &["(os error 28)", "(os error 122)"] } else { codes };
    if codes.iter().any(|code| message.contains(code)) { DISK_FULL.into() } else { message }
}

/// Before a start: the servers save all the time, so without room the visit would end at the first save.
pub fn room_to_play(folder: &Path) -> Result<()> {
    let trial = folder.join(format!(".room-{}.tmp", std::process::id()));
    let written = fs::write(&trial, vec![1; 8 << 20]); // (R) logs and saves of an evening
    let _ = fs::remove_file(&trial);
    match written {
        Err(error) if disk_full(&error) => Err(DISK_FULL.into()),
        _ => Ok(()), // any other trouble has its own message where it matters
    }
}

fn io_error(error: io::Error) -> String {
    // Local paths and auth-bearing batch/config contents do not enter UI logs.
    if error.kind() == io::ErrorKind::NotFound {
        return "A client file is missing. Download the client again in Settings to repair it."
            .into();
    }
    if disk_full(&error) {
        return DISK_FULL.into();
    }
    "The launcher could not read or write a file. Check that you may change its folder, and that no other program uses it.".into()
}

fn no_link(path: &Path) -> Result<fs::Metadata> {
    // Wine shows the top of a drive other than C: as a link (it is one, in dosdevices/). Only the
    // player can change that, so look at the folder behind it.
    let metadata = if path.parent().is_none() && on_wine() {
        fs::metadata(path)
    } else {
        fs::symlink_metadata(path)
    }
    .map_err(io_error)?;
    let linked = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        linked || metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT, includes junctions.
    };
    if linked {
        return Err(
            "Symlinks and junctions are not allowed in the client or server folders. Put the launcher and your client in ordinary folders."
                .into(),
        );
    }
    Ok(metadata)
}

fn regular(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = root.join(relative);
    if !no_link(&path)?.is_file() || !path.canonicalize().map_err(io_error)?.starts_with(root) {
        return Err(format!("Missing or unsafe client file: {relative}"));
    }
    Ok(path)
}

fn hard_link(path: &Path) -> Result<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        // BY_HANDLE_FILE_INFORMATION is thirteen DWORDs (the three FILETIMEs
        // each occupy two DWORDs); nNumberOfLinks is DWORD 10. Bind this one
        // existing OS function without adding a platform wrapper dependency.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandle(
                handle: *mut std::ffi::c_void,
                info: *mut [u32; 13],
            ) -> i32;
        }
        let file = File::open(path).map_err(io_error)?;
        let mut info = [0_u32; 13];
        // SAFETY: file owns a live handle. info has the Win32 structure's exact
        // 52-byte size and DWORD alignment and remains valid through this call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        Ok(info[10] > 1)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(fs::metadata(path).map_err(io_error)?.nlink() > 1)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        Err("Unsupported file safety checks on this platform.".into())
    }
}

fn safe_target(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = root.join(relative);
    if path.try_exists().map_err(io_error)? {
        regular(root, relative)?;
        if hard_link(&path)? {
            return Err("Refusing to replace a hard-linked client file.".into());
        }
    } else if fs::symlink_metadata(&path).is_ok() {
        return Err("Refusing a dangling link at a client target.".into());
    }
    if !path
        .parent()
        .ok_or("Missing target parent")?
        .canonicalize()
        .map_err(io_error)?
        .starts_with(root)
    {
        return Err("Client target escapes its folder.".into());
    }
    Ok(path)
}

fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(io_error)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > limit {
        return Err("Client configuration or locale file exceeds its size limit.".into());
    }
    Ok(bytes)
}

/// Beside the client: its volume is no longer the old launcher's mute.
const SOUND_MARK: &str = ".osfr-sound";

/// The community host's client has no UserOptions.ini (the game writes its own on first run) and no
/// FreeRealms.bat. The launcher starts from these, which hold only what it sets and passes on.
const DEFAULT_OPTIONS: &str = "[Display]\nWindowedWidth=1280\nWindowedHeight=720\nMode=Windowed\nMaximized=0\n\n[Sound]\nMaster=1.000000\n";
const DEFAULT_BATCH: &str =
    "start /min FreeRealms.exe inifile=ClientConfig.ini ShowMemberLoadingScreen=0 Country=US\n";

/// A client config file, or `fallback` when the client has none at all.
fn text_or(root: &Path, name: &str, fallback: &str) -> Result<String> {
    match fs::symlink_metadata(root.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(fallback.to_owned()),
        _ => text(root, name),
    }
}

fn text(root: &Path, name: &str) -> Result<String> {
    let bytes = bounded_read(&regular(root, name)?, CONFIG_LIMIT)?;
    let text =
        String::from_utf8(bytes).map_err(|_| "Client configuration must be UTF-8.".to_owned())?;
    Ok(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

fn replace_setting(text: &str, key: &str, value: &str) -> Result<String> {
    let prefix = format!("{key}=");
    if text
        .lines()
        .filter(|line| line.starts_with(&prefix))
        .count()
        != 1
    {
        return Err(format!("Configuration must have exactly one {key}= line."));
    }
    Ok(text
        .split('\n')
        .map(|line| {
            if line.starts_with(&prefix) {
                format!("{prefix}{value}")
            } else {
                line.into()
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The config with every web address of the dead official service pointed at nothing.
/// `GameCrashUrl` is left blank instead: the client hands it to Windows to open in the player's
/// browser when a start fails, and skips that when it is empty (exe 0x8efc0d). Without the line it
/// would open its built-in www.freerealms.com page.
fn offline_urls(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while let Some(start) = rest
        .find("http://")
        .into_iter()
        .chain(rest.find("https://"))
        .min()
    {
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        output.push_str("http://127.0.0.1:9/");
        rest = &rest[end..];
    }
    output.push_str(rest);
    output
        .split('\n')
        .map(|line| {
            if line.starts_with("Address=lvsadp") {
                "Address=127.0.0.1"
            } else if line.starts_with("GameCrashUrl=") {
                "GameCrashUrl="
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Parse data only. Never execute the batch, expand variables or invoke a shell.
fn tokens(line: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            '&' | '|' | '<' | '>' | '^' | '%' | '\0' => {
                return Err("Unsupported batch syntax in client arguments.".into());
            }
            _ => word.push(c),
        }
    }
    if quoted {
        return Err("Unclosed quote in client arguments.".into());
    }
    if !word.is_empty() {
        words.push(word);
    }
    Ok(words)
}

fn launch_arguments(batch: &str, endpoint: &str, token: SessionToken) -> Result<Vec<String>> {
    let mut commands = Vec::new();
    for line in batch.lines() {
        let trimmed = line.trim_start().trim_start_matches('@');
        // Only tokenize candidate executable commands, not unrelated echo text.
        let first = trimmed.split_whitespace().next().unwrap_or("");
        if !first.eq_ignore_ascii_case("start") && !first.eq_ignore_ascii_case("FreeRealms.exe") {
            continue;
        }
        let words = tokens(trimmed)?;
        let mut index = usize::from(
            words
                .first()
                .is_some_and(|s| s.eq_ignore_ascii_case("start")),
        );
        if index == 1 {
            while words.get(index).is_some_and(|s| s.starts_with('/')) {
                index += 1;
            }
        }
        if words
            .get(index)
            .is_some_and(|s| s.eq_ignore_ascii_case("FreeRealms.exe"))
        {
            commands.push(words[index + 1..].to_vec());
        }
    }
    if commands.len() != 1 {
        return Err("FreeRealms.bat must contain exactly one FreeRealms.exe command.".into());
    }
    let mut arguments = Vec::new();
    let mut ini = 0;
    for argument in &commands[0] {
        let (name, _) = argument
            .split_once('=')
            .ok_or("Client arguments must be name=value pairs.")?;
        match name.to_ascii_lowercase().as_str() {
            "guid" | "ticket" | "key" | "cassessionid" | "sessionid" | "server" => (),
            "inifile" => {
                ini += 1;
                arguments.push("inifile=Baseline.ini".into());
            }
            "internationalization:locale" => (), // Append exactly one validated override.
            "showmemberloadingscreen" | "country" => arguments.push(argument.clone()),
            _ => return Err("Unsupported argument name in FreeRealms.bat.".into()),
        }
    }
    if ini != 1 {
        return Err("FreeRealms.bat must have exactly one inifile= argument.".into());
    }
    arguments.extend([
        format!("Server={endpoint}"),
        format!("SessionId={}", token.0),
        "Internationalization:Locale=8".into(),
        "GameAccountManagement:UriRoot=http://127.0.0.1:9/".into(),
    ]);
    Ok(arguments)
}

/// The realm's card service (`card_game.json` `launch.port`).
pub const CARD_PORT: u16 = 17782;

/// The card window's `host.svr`, all of it the realm. The client reloads this file on every connect,
/// and its `host` and `port` beat the address the gateway answers with, so a realm behind a router
/// needs no public address of its own, only this port forwarded. The community install's copy names
/// someone else's server.
/// The client splits lines on `:`, so an IPv6 realm gets an empty file: no card window, and no
/// stranger's address either.
fn card_hosts(endpoint: &str) -> Vec<u8> {
    match endpoint.rsplit_once(':') {
        Some((host, _)) if !host.starts_with('[') => {
            format!("host {host}\nport {CARD_PORT}\nghost {host}\ngport {CARD_PORT}\n").into_bytes()
        }
        _ => Vec::new(),
    }
}

struct Change {
    relative: String,
    contents: Vec<u8>,
    original: Option<Vec<u8>>,
}

/// In the client's folder: this launcher has looked at its full-screen size once.
const MENDED: &str = ".full-screen-size-checked";

/// No Debug: arguments contain the short-lived Session handoff.
pub struct LaunchPlan {
    root: PathBuf,
    changes: Vec<Change>,
    arguments: Vec<String>,
    endpoint: String,
    /// When `arguments`' session token was issued.
    issued: Instant,
    backup: PathBuf,
    /// None for the community host's client, which reads its assets locally.
    assets: Option<assets::Responder>,
}

impl LaunchPlan {
    pub fn build(
        client: &Path,
        endpoint: &str,
        locale: Option<&Path>,
        settings: LaunchSettings,
        login: &mut dyn LoginProvider,
    ) -> Result<Self> {
        validate_endpoint(endpoint)?;
        settings.validate()?;
        let root = client.canonicalize().map_err(io_error)?;
        if !root.is_dir() || !no_link(&root.join("locale"))?.is_dir() {
            return Err("Choose a client folder containing a regular locale directory.".into());
        }
        let mut signature = [0; 2];
        File::open(regular(&root, "FreeRealms.exe")?)
            .map_err(io_error)?
            .read_exact(&mut signature)
            .map_err(io_error)?;
        if signature != *b"MZ" {
            return Err("FreeRealms.exe has no Windows executable signature.".into());
        }
        for name in LOCALE {
            regular(&root, &format!("locale/{name}"))?;
        }
        // The original install streams assets from an asset server, so the launcher serves them
        // locally (and needs Assets_manifest.txt). The community host's client is set to read them
        // from its own folder (file://./manifest) but ships without the world packs, so it streams
        // them from the community asset server instead, as the community's own setup does.
        let config = text(&root, "ClientConfig.ini")?;
        let local_assets = config.lines().any(|line| {
            line.trim()
                .to_ascii_lowercase()
                .starts_with("indirectserveraddress=file://")
        });
        // 0.3.13: the passthrough fetches over https. The launcher's URL rules refuse plain http
        // to anything but loopback, so `COMMUNITY_ASSETS_URL` (the client's own http form) made
        // every asset the client held no copy of a 404: Brawler's outfit, Blackspore's terrain.
        // A81 (2026-12-02): every community client with its own manifest goes through the
        // Responder, not only one with the fill pack. The Responder answers
        // `manifest.crc` from that manifest, so the game starts while the community host is down
        // (its 522 ended every direct start with exit code 27, "Failed to receive the manifest crc
        // file"). The full install writes the manifest; only a client without one streams direct.
        let assets = if local_assets && root.join("Assets_manifest.txt").is_file() {
            Some(assets::Responder::start_with_upstream(
                &root,
                Some(full_assets::ASSETS),
            )?)
        } else if local_assets {
            None
        } else {
            Some(assets::Responder::start(&root)?)
        };
        let config = offline_urls(&replace_setting(&config, "Server", endpoint)?);
        let baseline = replace_setting(
            &config,
            "IndirectServerAddress",
            assets
                .as_ref()
                .map_or(COMMUNITY_ASSETS_URL, |a| a.url.as_str()),
        )?;
        let baseline = if baseline.lines().any(|l| l.starts_with("TcgServerAddress=")) {
            replace_setting(&baseline, "TcgServerAddress", card_art::SET_ADDRESS)?
        } else {
            baseline
        };
        // Launchers before 0.4.0 muted the game at every start. Undo that once; after that the
        // volume, also a volume of 0, is the player's.
        let unmute = !root.join(SOUND_MARK).exists();
        let set = |mut options: String| {
            if unmute && options.lines().any(|line| line.trim_end() == "Master=0.000000") {
                options = replace_setting(&options, "Master", "1.000000")?;
            }
            for (key, value) in [
                ("WindowedWidth", settings.width.to_string()),
                ("WindowedHeight", settings.height.to_string()),
                ("Mode", "Windowed".into()),
                ("Maximized", u32::from(settings.fill).to_string()),
            ] {
                options = replace_setting(&options, key, &value)?;
            }
            Ok(options)
        };
        // The game writes this file, so a hostile realm can ruin it: that must not stop the next
        // launch.
        let options = text_or(&root, "UserOptions.ini", DEFAULT_OPTIONS)
            .and_then(set)
            .or_else(|_| set(DEFAULT_OPTIONS.into()))?;
        let mut contents = vec![
            ("Baseline.ini".into(), baseline.into_bytes()),
            ("UserOptions.ini".into(), options.into_bytes()),
            ("host.svr".into(), card_hosts(endpoint)),
        ];
        if unmute {
            contents.push((SOUND_MARK.into(), Vec::new()));
        }
        if let Some(locale) = locale {
            let source = locale.canonicalize().map_err(io_error)?;
            if !source.is_dir() {
                return Err("Locale overlay must be a directory.".into());
            }
            for name in LOCALE {
                let from = regular(&source, name)?;
                let to = safe_target(&root, &format!("locale/{name}"))?;
                if from.canonicalize().map_err(io_error)? != to.canonicalize().map_err(io_error)? {
                    contents.push((format!("locale/{name}"), bounded_read(&from, LOCALE_LIMIT)?));
                }
            }
        }
        let mut changes = Vec::new();
        for (relative, bytes) in contents {
            let target = safe_target(&root, &relative)?;
            let original = if target.exists() {
                Some(bounded_read(&target, LOCALE_LIMIT)?)
            } else {
                None
            };
            changes.push(Change {
                relative,
                contents: bytes,
                original,
            });
        }
        let parent = root.join(".friend-launcher-backups");
        if parent.exists() && !no_link(&parent)?.is_dir() {
            return Err("Unsafe backup directory.".into());
        }
        if !parent.exists() && fs::symlink_metadata(&parent).is_ok() {
            return Err("Unsafe backup link.".into());
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "System clock precedes the Unix epoch.")?
            .as_nanos();
        let backup = parent.join(format!("w86-{stamp}-{}", std::process::id()));
        let issued = Instant::now();
        let arguments = launch_arguments(
            &text_or(&root, "FreeRealms.bat", DEFAULT_BATCH)?,
            endpoint,
            login.session(endpoint)?,
        )?;
        Ok(Self {
            root,
            changes,
            arguments,
            endpoint: endpoint.to_owned(),
            issued,
            backup,
            assets,
        })
    }

    /// L071: point the client's portrait upload (`[Portrait] UploadUrl`) at the realm's gateway,
    /// which serves `/image` on its own port. A config without that line is left as it is; the
    /// offline rewrite otherwise sends uploads to a dead address.
    pub fn with_portrait_upload(mut self, gateway: std::net::SocketAddr) -> Result<Self> {
        if let Some(change) = self
            .changes
            .iter_mut()
            .find(|change| change.relative == "Baseline.ini")
        {
            let text = String::from_utf8(change.contents.clone())
                .map_err(|_| "Baseline.ini is not UTF-8.")?;
            if text.lines().any(|line| line.starts_with("UploadUrl=")) {
                change.contents =
                    replace_setting(&text, "UploadUrl", &format!("http://{gateway}/image"))?
                        .into_bytes();
            }
        }
        Ok(self)
    }

    /// The game's full-screen button takes the size of the main `screen`. Without these lines the game writes the
    /// smallest size of that shape itself, 1280 x 768 on a wide screen (exe 0x790ab0), and full screen is then blurred.
    /// Older launchers let it, so that size makes room once ([`MENDED`]). Any other, and the same one later, is the
    /// player's choice.
    pub fn with_full_screen(mut self, screen: Option<(u32, u32)>) -> Self {
        let options = self.changes.iter_mut().find(|change| change.relative == "UserOptions.ini");
        if let (Some((width, height)), Some(options)) = (screen.filter(|size| size.0 >= 1024 && size.1 >= 768), options)
            && let Ok(text) = std::str::from_utf8(&options.contents)
        {
            let first = !self.root.join(MENDED).exists();
            let own = |line: &str| matches!(line.trim_end(), "FullscreenWidth=1280" | "FullscreenHeight=768");
            let kept: String = text.split_inclusive('\n').filter(|line| !own(line)).collect();
            let text = if text.split('\n').filter(|line| own(line)).count() == 2 && first { &kept } else { text };
            if !text.contains("FullscreenWidth") && !text.contains("FullscreenHeight") {
                let lines = format!("FullscreenWidth={width}\nFullscreenHeight={height}\nWindowedWidth=");
                options.contents = text.replacen("WindowedWidth=", &lines, 1).into_bytes();
            }
            if first {
                self.changes.push(Change { relative: MENDED.into(), contents: Vec::new(), original: None });
            }
        }
        self
    }

    pub fn changed_files(&self) -> impl Iterator<Item = &str> {
        self.changes.iter().map(|change| change.relative.as_str())
    }

    /// Back up everything before replacing anything. Each replace is atomic;
    /// ordinary I/O failure rolls back completed writes. Backups survive errors.
    /// (R) Concurrent hostile local mutation and power-loss transactions remain
    /// outside this skeleton's boundary; use a private, user-owned client copy.
    pub fn apply(&self) -> Result<PathBuf> {
        if !no_link(&self.root.join("locale"))?.is_dir() {
            return Err("Unsafe locale directory.".into());
        }
        // A client whose card window can't be prepared still plays everything else.
        if let Err(error) = card_art::install(&self.root) {
            log::warn!("card window: {error}");
        }
        for change in &self.changes {
            let target = safe_target(&self.root, &change.relative)?;
            let current = if target.exists() {
                Some(bounded_read(&target, LOCALE_LIMIT)?)
            } else {
                None
            };
            if current != change.original {
                return Err("Client files changed since preparation. Prepare again.".into());
            }
        }
        let parent = self.backup.parent().ok_or("Missing backup parent")?;
        if !parent.exists() {
            fs::create_dir(parent).map_err(io_error)?;
        }
        if !no_link(parent)?.is_dir()
            || !parent
                .canonicalize()
                .map_err(io_error)?
                .starts_with(&self.root)
        {
            return Err("Unsafe backup path.".into());
        }
        fs::create_dir(&self.backup).map_err(io_error)?;
        for change in &self.changes {
            if let Some(original) = &change.original {
                let backup = self.backup.join(&change.relative);
                if let Some(parent) = backup.parent() {
                    fs::create_dir_all(parent).map_err(io_error)?;
                }
                write_new(&backup, original)?;
            }
        }
        for (index, change) in self.changes.iter().enumerate() {
            if let Err(error) = self.replace(change, &change.contents) {
                let mut rollback_ok = true;
                for previous in self.changes[..index].iter().rev() {
                    let result = if let Some(original) = &previous.original {
                        self.replace(previous, original)
                    } else {
                        fs::remove_file(self.root.join(&previous.relative)).map_err(io_error)
                    };
                    rollback_ok &= result.is_ok();
                }
                return Err(if rollback_ok {
                    error
                } else {
                    "Preparation and rollback failed. Restore .friend-launcher-backups before playing.".into()
                });
            }
        }
        // An artwork failure must not undo a successful client preparation.
        if let Err(error) = welcome::install(&self.root, &self.backup) {
            log::warn!("Welcome artwork: {error}");
        }
        Ok(self.backup.clone())
    }

    fn replace(&self, change: &Change, bytes: &[u8]) -> Result<()> {
        let target = safe_target(&self.root, &change.relative)?;
        let temporary = self.backup.join("replace.tmp");
        write_new(&temporary, bytes)?;
        if fs::rename(&temporary, target).is_err() {
            let _ = fs::remove_file(&temporary);
            return Err("Could not replace a client file; existing backups were preserved.".into());
        }
        Ok(())
    }

    /// Explicitly called only from Play. Tests and screenshot mode never call it.
    /// Keep the returned responder as long as the client runs: it serves its assets. `login` gives
    /// a fresh session if the client crashes as it starts and must be started again.
    pub fn launch(
        self,
        protection: Protection,
        login: Box<dyn LoginProvider + Send>,
    ) -> Result<(Game, Option<assets::Responder>)> {
        let game = Game::start(game::Start {
            root: self.root,
            arguments: self.arguments,
            protection,
            endpoint: self.endpoint,
            login,
            issued: self.issued,
        })?;
        Ok((game, self.assets))
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(io_error)
}

#[cfg(test)]
mod tests;
