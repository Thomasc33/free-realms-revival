#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod admin_api;
mod age_gate;
mod book;
mod controller;
mod counting;
mod diagnostics;
mod download;
mod hosted_reports;
mod modding;
mod moving;
mod own_world;
mod packs;
mod problem;
mod redesign;
mod runner;
mod shared_id;
mod strangers;

/// The status line a fresh launcher starts with; the Get started button stands in for it.
pub(crate) const INTRO: &str = "Download the client on Play or choose an existing folder in Settings.";
mod theme;

use controller::{Controller, Navigation};
use eframe::egui::{self, Color32, RichText, Vec2};
use osfr_launcher::{
    Ending, Game, LaunchPlan, LaunchSettings, LocalLoginStub, LoginProvider, Protection, SessionToken,
    UNPROTECTED,
    assets::Responder,
    auth::{self, AuthError},
    client_fixes::Choice,
    full_assets,
    interface_size::InterfaceSize,
    local::{LocalRealm, LocalSettings, Servers, StartWatch},
    patch::{self, PatchReport, PatchSource, Progress},
    platform,
    release::{self, ReleaseSource},
};
use std::{
    cell::Cell,
    fs::File,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const AUTH_BROKER_PORT: u16 = 20043;

fn load_banner(ctx: &egui::Context) -> Result<egui::TextureHandle, String> {
    // (R) Fit bundled art to the current limit, including before the first frame.
    let limit = ctx.input(|input| input.max_texture_side) as u32;
    let image = image::load_from_memory(include_bytes!("../assets/ui/logo.png"))
        .map_err(|_| "The bundled banner could not be decoded.".to_owned())?
        .thumbnail(limit, limit)
        .into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(ctx.load_texture(
        "Free Realms Revival banner",
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}

fn save_capture(path: &Path, screenshot: &egui::ColorImage) -> Result<(), image::ImageError> {
    use image::ImageEncoder;
    let rgba: Vec<u8> = screenshot
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    // Exclusive creation also protects against a file appearing after CLI validation.
    let file = File::options().write(true).create_new(true).open(path)?;
    image::codecs::png::PngEncoder::new(file).write_image(
        &rgba,
        screenshot.width() as u32,
        screenshot.height() as u32,
        image::ExtendedColorType::Rgba8,
    )
}

pub(crate) struct Server {
    pub(crate) name: String,
    pub(crate) address: String,
    pub(crate) profile_id: String,
    pub(crate) patch: PatchSource,
}

impl Server {
    /// The realm the launcher runs itself. A realm joined at 127.0.0.1 is not it: that is a
    /// dedicated server on this PC, or the near end of a tunnel.
    fn is_local(&self) -> bool {
        let own = self.profile_id.is_empty() || self.profile_id == LOCAL_PROFILE;
        own && self.address.starts_with("127.0.0.1")
    }
}

pub(crate) struct JoinedRealm {
    pub(crate) profile: auth::Profile,
    pub(crate) address: String,
    pub(crate) public_key: String,
}

type PatchSelection = (String, usize, PatchSource);
struct PatchJob {
    selection: PatchSelection,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<patch::PatchReport, String>>,
}

/// The client download's report, then the full asset install's.
type ClientOutcome = Result<(PatchReport, Result<PatchReport, String>), String>;

/// L070: the client download from the community host, running off the UI thread.
struct ClientJob {
    folder: PathBuf,
    cancel: Arc<AtomicBool>,
    /// Only a finished base client and asset pass may switch the main button to Play.
    result: mpsc::Receiver<ClientOutcome>,
    progress: Arc<Mutex<Progress>>,
}

/// The local server's install or update check, running off the UI thread.
struct ServerJob {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<release::Outcome, String>>,
    progress: Arc<Mutex<Progress>>,
    had_server: bool,
    /// The last text this job put on the message line; it rewrites only its own text.
    shown: String,
    /// The message line before the check began, restored when the server is already current.
    before: String,
    pace: download::Pace,
}

impl ServerJob {
    /// Files come in, which can be paused. What is here stays for the next time.
    fn downloads(&self) -> bool {
        self.progress.lock().is_ok_and(|progress| progress.phase == "Downloading")
    }
}

/// The message line for a server job: `done` is its result once it has finished. `None` means
/// nothing worth saying (the installed server is already the latest release).
fn server_message(
    had_server: bool,
    progress: &Progress,
    done: Option<&Result<release::Outcome, String>>,
    pace: &download::Pace,
) -> Option<String> {
    let reason = |error: &str| error.split(" Try again").next().unwrap_or_default().trim_end_matches('.').to_owned();
    Some(match done {
        Some(Ok(outcome)) if !outcome.installed => return None,
        Some(Ok(outcome)) if had_server => format!(
            "Your own world was updated to {}. Press PLAY NOW! when you are ready.",
            outcome.tag
        ),
        Some(Ok(outcome)) => format!(
            "Your own world is here ({}). Press PLAY NOW! to start it.",
            outcome.tag
        ),
        Some(Err(error)) if error == osfr_launcher::DISK_FULL => error.clone(),
        Some(Err(error)) if had_server => format!(
            "Could not check for an update of your own world ({}). You can play what is installed.",
            reason(error)
        ),
        Some(Err(error)) => format!("Could not download your own world ({}). PLAY NOW! tries again.", reason(error)),
        None => {
            // Short: it has one line beside the buttons, and a small window shows only its middle or the percents.
            match progress.phase {
                "Update available" if had_server => "A world update is available.".into(),
                "Update available" => "Downloading your own world...".into(),
                "Installing" => "Installing your own world...".into(),
                "Verifying" | "Downloading" if progress.files_total > 0 => {
                    let name = if had_server { "World update" } else { "Your world" };
                    let percent = (progress.bytes_done.saturating_mul(100) / progress.bytes_total.max(1)).min(100);
                    let rest = pace.rest(progress.bytes_total.saturating_sub(progress.bytes_done));
                    format!("{name}: {percent}%{}", rest.map_or_else(String::new, |rest| format!(", {rest}")))
                }
                "Verifying" => "Checking your own world...".into(),
                _ => "Looking for a world update...".into(),
            }
        }
    })
}

// (R) Discovery selects existing trusted profiles through auth's validation;
// it never reads private keys or learns trust metadata from the network.
fn saved_profiles() -> Vec<(String, String)> {
    let mut profiles: Vec<_> = auth::profiles().into_iter().map(|p| (p.id, p.display_name)).collect();
    profiles.sort_by(|a, b| a.1.cmp(&b.1));
    profiles
}

pub(crate) fn parse_server_identity(input: &str) -> Option<[u8; 32]> {
    fn nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    let hex = input.trim().as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let mut identity = [0; 32];
    for (byte, pair) in identity.iter_mut().zip(hex.chunks_exact(2)) {
        *byte = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(identity)
}

pub(crate) fn short_fingerprint(identity: &[u8; 32]) -> String {
    identity[..8]
        .chunks_exact(2)
        .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
        .collect::<Vec<_>>()
        .join("-")
}

pub(crate) const BAD_ADDRESS: &str = "Use an address like 203.0.113.7:20042.";

/// A realm or account address a login can go to: a literal IP with its port. The login never looks
/// up a host name, so such a realm could be listed but never played.
pub(crate) fn realm_address(address: &str) -> Option<std::net::SocketAddr> {
    let address: std::net::SocketAddr = address.trim().parse().ok()?;
    (address.port() != 0 && auth::broker_ip_allowed(address.ip())).then_some(address)
}

/// The broker listens on the realm host's address, by default one port above the login; a host with ports of its own is
/// first tried the same way, and its join details name the port where that is wrong;
/// a host on loopback or a LAN/VPN address shares it (Security Model decision 2).
/// Nothing for an address that cannot be read, never this computer instead.
pub(crate) fn default_broker(address: &str) -> String {
    address
        .trim()
        .parse::<std::net::SocketAddr>()
        .map(|realm| std::net::SocketAddr::new(realm.ip(), realm.port().checked_add(1).unwrap_or(AUTH_BROKER_PORT)).to_string())
        .unwrap_or_default()
}

/// T771: the local realm's launcher profile id.
const LOCAL_PROFILE: &str = "local-realm";

/// The bucket's extra game files, for an install from before them. A failure only leaves them out:
/// the game still starts.
fn extra_files(client: &std::path::Path) {
    let stop = std::sync::atomic::AtomicBool::new(false);
    if let Err(error) = osfr_launcher::fill::install(client, &stop) {
        log::warn!("extra game files: {error}");
    }
    if let Err(error) = osfr_launcher::card_art::fetch_art(client, &stop) {
        log::warn!("card art: {error}");
    }
}

/// Where the client and the local server live (`platform::install_home`). A80: in Windows
/// %LOCALAPPDATA%\FreeRealmsExpanded, with an old install beside the exe moved there
/// (`local::adopt_install`); the exe's own folder only when the system names no home. A screenshot run (`adopt` false) moves nothing.
fn launcher_folder(adopt: bool) -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)?;
    let home = platform::install_home();
    Some(match home {
        // Only the Windows launcher ever kept its files beside itself.
        Some(home) if adopt && cfg!(windows) => osfr_launcher::local::adopt_install(&exe, &home),
        Some(home) if adopt => {
            if let Err(error) = std::fs::create_dir_all(&home) {
                log::warn!("could not make the launcher's folder: {error}");
            }
            home
        }
        Some(home) => home,
        None => exe,
    })
}

/// The line under PLAY while the game starts.
fn starting(text: &str) -> String {
    if platform::USES_WINE && !osfr_launcher::wine::prepared() {
        return "Preparing the game for this computer. Only the first time takes a minute or two...".into();
    }
    text.into()
}

/// On macOS and Linux the game needs Wine. Before any login and server: the first time takes minutes.
fn ready_to_run() -> Result<(), String> {
    if platform::USES_WINE {
        osfr_launcher::wine::ready()?;
    }
    Ok(())
}

/// The stock character select lists ids, not names; a client without the known movie is skipped
/// and a failure never stops play.
fn character_select_names(client: &Path) {
    if let Err(error) = osfr_launcher::character_select::ensure_names(client) {
        log::warn!("character select names: {error}");
    }
}

/// What kept the last start from giving the game the chosen interface size.
static SIZE_TROUBLE: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
fn size_trouble() -> Option<&'static str> {
    *SIZE_TROUBLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tests only: a login that is not on the disk, of a server that does not answer.
#[cfg(test)]
const TEST_LOGIN: &str = "test-login";

fn saved_login(id: &str) -> Result<auth::Profile, AuthError> {
    #[cfg(test)]
    if id == TEST_LOGIN {
        return auth::Profile::new(id, "Test", "127.0.0.1:1", [7; 32], "Rowan");
    }
    auth::load_profile(id)
}

/// Everything a start changes in the client, while no other launcher does. The game's own files as
/// they were before the last start's mods, first of all: what comes after may add to the same files.
/// Trouble with a single step never stops play.
fn prepare_client(
    client: &Path,
    content: Option<&Path>,
    fixes: Choice,
    looks: &modding::Start,
) -> Result<(), String> {
    let turn = osfr_launcher::mods::Turn::take(client)?;
    if let Err(error) = osfr_launcher::mods::undress(client, &turn) {
        log::warn!("mods of the last game: {error}");
    }
    character_select_names(client);
    if let Some(content) = content {
        client_text(client, content);
    }
    *SIZE_TROUBLE.lock().unwrap_or_else(|e| e.into_inner()) = osfr_launcher::client_fixes::apply(client, fixes);
    extra_files(client);
    looks.dress(client, &turn);
    Ok(())
}

/// L073: text the local server release shows that the stock locale lacks goes into the player's
/// own locale. ponytail: a Settings locale overlay folder replaces these rows for that launch.
fn client_text(client: &Path, content: &Path) {
    match osfr_launcher::client_text::ensure_rows(client, &content.join("locale-additions.json")) {
        Ok(0) => (),
        Ok(added) => log::info!("added {added} text rows to the client locale"),
        Err(error) => log::warn!("client text: {error}"),
    }
}

/// T771: start the local servers, then prepare and launch the client against the local login port.
/// The returned realm must live as long as the client. `servers` is set before the first server starts.
fn start_local(
    local: &LocalSettings,
    client: &Path,
    locale: Option<&Path>,
    settings: LaunchSettings,
    fixes: Choice,
    protection: Protection,
    mut looks: modding::Start,
    watch: &Arc<StartWatch>,
    servers: &mut Option<Servers>,
) -> Result<(Game, Option<Responder>, LocalRealm), String> {
    let realm_dir = auth::ensure_profile_directory(LOCAL_PROFILE)
        .map_err(auth_error_message)?
        .join("realm");
    // The stock creator tables fail osfr-login's pin; the overlay goes into the client copy first.
    osfr_launcher::local::ensure_creator_overlay(client).map_err(|e| e.to_string())?;
    prepare_client(client, Some(&local.content), fixes, &looks)?;
    *servers = Some(watch.servers());
    let (realm, faulty) = LocalRealm::start_with_mods(local, client, &realm_dir, watch)
        .map_err(|error| osfr_launcher::local::start_trouble(&error, !local.mods.is_empty()))?;
    if !faulty.is_empty() {
        looks.leave_out(client, &faulty);
    }
    let mut login = Box::new(RealmLogin {
        profile_id: LOCAL_PROFILE.into(),
        broker: Some(realm.broker),
    });
    let plan = LaunchPlan::build(
        client,
        &realm.login.to_string(),
        locale,
        settings,
        login.as_mut(),
    )?
    .with_portrait_upload(realm.gateway)?
    .with_full_screen(platform::main_screen());
    plan.apply()?;
    watch.launching().map_err(|error| error.to_string())?;
    let (child, responder) = plan.launch(protection, login)?;
    Ok((child, responder, realm))
}

pub(crate) fn create_join_profile_with(
    address: &str,
    broker: &str,
    identity_hex: &str,
    account_handle: &str,
    profile_id: &str,
    create_key: impl FnOnce(&str) -> Result<String, AuthError>,
    save_profile: impl FnOnce(&auth::Profile) -> Result<(), AuthError>,
) -> Result<JoinedRealm, String> {
    realm_address(address).ok_or(BAD_ADDRESS)?;
    let identity = parse_server_identity(identity_hex)
        .ok_or_else(|| "Paste the host's 64-digit hexadecimal server identity.".to_owned())?;
    let fingerprint = short_fingerprint(&identity);
    let display_name = format!("{account_handle} ({fingerprint})");
    let profile = auth::Profile::new(profile_id, &display_name, broker, identity, account_handle)
        .map_err(auth_error_message)?;
    let public_key = create_key(profile_id).map_err(auth_error_message)?;
    save_profile(&profile).map_err(auth_error_message)?;
    Ok(JoinedRealm {
        profile,
        address: address.to_owned(),
        public_key,
    })
}

pub(crate) fn register_joined_profile(
    joined: &JoinedRealm,
    servers: &mut Vec<Server>,
    profiles: &mut Vec<(String, String)>,
) -> usize {
    let profile = &joined.profile;
    if !profiles.iter().any(|(id, _)| id == &profile.id) {
        profiles.push((profile.id.clone(), profile.display_name.clone()));
        profiles.sort_by(|a, b| a.1.cmp(&b.1));
    }
    servers.push(Server {
        name: format!("Realm ({})", short_fingerprint(&profile.server_identity)),
        address: joined.address.clone(),
        profile_id: profile.id.clone(),
        patch: PatchSource::default(),
    });
    servers.len() - 1
}

pub(crate) fn profile_label<'a>(id: &str, profiles: &'a [(String, String)]) -> &'a str {
    profiles
        .iter()
        .find(|(profile_id, _)| profile_id == id)
        .map(|(_, name)| name.as_str())
        .unwrap_or("Local login")
}

pub(crate) fn copy_public_key(public_key: &str, copy: impl FnOnce(String)) {
    copy(public_key.to_owned());
}

fn next_profile_id(profiles: &[(String, String)]) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let base = format!("realm-{now:x}");
    let mut candidate = base.clone();
    let mut suffix = 2;
    while profiles.iter().any(|(id, _)| id == &candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

struct RealmLogin {
    profile_id: String,
    /// L070: this PC's own realm, logged in at the address the launcher started it on.
    broker: Option<std::net::SocketAddr>,
}

impl RealmLogin {
    fn session_with(
        &self,
        endpoint: &str,
        load_profile: impl FnOnce(&str) -> Result<auth::Profile, AuthError>,
        authenticate: impl FnOnce(&auth::Profile) -> Result<SessionToken, AuthError>,
    ) -> osfr_launcher::Result<SessionToken> {
        if self.profile_id.trim().is_empty() {
            return LocalLoginStub.session(endpoint);
        }
        let profile = load_profile(self.profile_id.trim()).map_err(auth_error_message)?;
        login_profile(&profile, authenticate)
    }
}

impl LoginProvider for RealmLogin {
    fn session(&mut self, endpoint: &str) -> osfr_launcher::Result<SessionToken> {
        match self.broker {
            Some(broker) => auth::login_local(&self.profile_id, broker).map_err(auth_error_message),
            None => self.session_with(endpoint, auth::load_profile, auth::login),
        }
    }
}

pub(crate) fn auth_error_message(error: AuthError) -> String {
    match error {
        AuthError::Refused => {
            "The server refused the login. Another player may have that name, or the host only lets in people on a list. Join again with another name, or ask the host to add yours.".into()
        }
        AuthError::WrongServerIdentity => {
            "Stopped: this server shows a different identity than the one you joined. Someone else may be pretending to be it. Ask the person who runs it, outside the game, before you join it again.".into()
        }
        _ => error.to_string(),
    }
}

fn login_profile(
    profile: &auth::Profile,
    authenticate: impl FnOnce(&auth::Profile) -> Result<SessionToken, AuthError>,
) -> osfr_launcher::Result<SessionToken> {
    authenticate(profile).map_err(auth_error_message)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusTarget {
    Cheats,
    RealmsTab,
    SettingsTab,
    Admin,
    RealmRow(usize),
    AddAddress,
    AddRealm,
    LoginProfile,
    Play,
    PauseDownload,
    JoinAddress,
    JoinBroker,
    JoinIdentity,
    JoinHandle,
    CreateKey,
    CopyPublicKey,
    Advanced,
    ClientFolder,
    OriginalFiles,
    LocaleFolder,
    WindowWidth,
    WindowHeight,
    FillScreen,
    ResolutionSmall,
    ResolutionLarge,
    ResolutionHuge,
    InterfaceSize(u16),
    ControllerToggle,
    PatchUrl,
    PatchMirror,
    PatchPin,
    CancelPatch,
    VerifyPatch,
    Back,
}

fn next_focus_index(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        Some(index) if forward => (index + 1) % len,
        Some(0) if !forward => len - 1,
        Some(index) => index - 1,
        None if forward => 0,
        None => len - 1,
    })
}

/// The notes and tag come from the same release response. Keep them until the user says Later.
struct LauncherOffer {
    tag: String,
    notes: String,
    state: UpdateState,
}

enum UpdateState {
    Offered,
    Installing(mpsc::Receiver<Result<(), String>>),
    Failed(String),
    Restarting,
}

/// One-shot background lookups must release their idle gate even if the worker exits early.
fn take_reply<T>(slot: &mut Option<mpsc::Receiver<T>>) -> Option<T> {
    let reply = match slot.as_ref()?.try_recv() {
        Ok(value) => Some(value),
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => None,
    };
    *slot = None;
    reply
}

pub(crate) struct Launcher {
    banner: egui::TextureHandle,
    art: theme::UiArt,
    servers: Vec<Server>,
    selected: usize,
    join_address: String,
    join_broker: String,
    join_broker_edited: bool,
    join_identity: String,
    join_handle: String,
    /// The player's own name for the realm to join; may be empty.
    join_own_name: String,
    /// Why the last Join did not work, for the Join window: it covers the line with the messages.
    join_note: String,
    join_public_key: Option<String>,
    join_preview: bool,
    /// The row the player is asked about, off the list or not, and its login: two rows can have the same one.
    removing: Option<(usize, String)>,
    client: String,
    locale: String,
    settings: LaunchSettings,
    /// The window size is still a default; fit it to the screen once that is known.
    fit_window: bool,
    /// No window size was ever saved, so it may become the whole screen.
    first_size: bool,
    /// Told once that this `FreeRealms.exe` is unknown, to a player who wants the original size anyway.
    unknown_told: bool,
    /// The room this screen has for the game's window, once known.
    room: Option<(f32, f32)>,
    /// Play without `client_fixes`, on the game's own files.
    original_files: bool,
    interface_size: InterfaceSize,
    settings_page: bool,
    /// Redesign 2026-10-30: the Host tab (hosting controls, setup check, HOST & PLAY).
    host_page: bool,
    /// v0.3.1: the realm chooser over the hero scene (Change).
    realm_popup: bool,
    /// Server browser: list the hosted realm, its name and description (saved in launcher.json).
    list_realm: bool,
    test_realm: bool,
    realm_name: String,
    realm_description: String,
    /// Server browser: the Servers tab, its list and search.
    servers_page: bool,
    browser: Vec<osfr_launcher::directory::Listing>,
    browser_rx: Option<mpsc::Receiver<osfr_launcher::directory::Listings>>,
    /// Which of the two server lists failed, for the Servers tab.
    browser_problems: Vec<String>,
    browser_search: String,
    /// The listed server being joined: its identity and the key that proves it (hex).
    join_proof: Option<(String, String)>,
    /// The warning about servers run by strangers, and the ones the player said yes to.
    strangers: strangers::Strangers,
    modding: modding::Modding,
    problem: problem::Problem,
    shared_id: shared_id::SharedId,
    /// Who may play with others (`age_gate.rs`): the answer, and the question on screen.
    age: age_gate::Age,
    counting: counting::Counting,
    /// The host has read that listing shows their home address.
    list_warned: bool,
    /// This host was on the list and has not accepted its present terms. `true`: they were told at a start.
    unlisted: Option<bool>,
    /// Favorite and recently played servers.
    book: book::Book,
    /// The directory to use; empty = osfr_launcher::directory::DIRECTORY_URL.
    directory_url: String,
    /// The running announce thread's stop flag and its status lines.
    announcer: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    announce_rx: Option<mpsc::Receiver<String>>,
    /// v0.3.3: the Join a friend's realm window is open.
    join_open: bool,
    /// v0.3.2: the public IP lookup running for the Host tab.
    ip_rx: Option<mpsc::Receiver<Option<std::net::Ipv4Addr>>>,
    /// v0.3.2: the remembered choices as last written to launcher.json.
    prefs_saved: String,
    /// The window size (native points) the zoom was last fitted to.
    fit_size: Vec2,
    /// v0.3.1: the release whose full notes show over the launcher.
    news_open: Option<osfr_launcher::release::NewsItem>,
    /// v0.3.12 (owner 2026-11-12): the welcome popup with the first steps is open.
    welcome_open: bool,
    /// Test aid: open the newest release's notes when the news arrives.
    notes_preview: bool,
    /// The client folder the fonts were last chosen for, and whether the game's font is in use.
    font_client: String,
    game_font: bool,
    /// Redesign 2026-10-30: release news for the Play tab, fetched once in the background.
    news: Vec<osfr_launcher::release::NewsItem>,
    news_rx: Option<mpsc::Receiver<Vec<osfr_launcher::release::NewsItem>>>,
    controller_on: bool,
    controller: Option<Controller>,
    controller_status: String,
    pending: Option<mpsc::Receiver<Result<(Game, Option<Responder>), String>>>,
    /// Host page: the names that may join (`whitelist.txt`); `None` lets anyone.
    approved: Option<String>,
    /// Settings: run the game in the sandbox (`sandbox.rs`). On unless the player turns it off.
    sandbox: bool,
    /// The realm the last start was for. Another one can be chosen while it is prepared.
    starting: String,
    /// The realm whose sandbox could not be set up, and why: the player is asked what to do.
    unprotected: Option<(String, String)>,
    /// The realm of a start without the sandbox that waits for the server's mods. Only that start
    /// may use it: every such wait sets it anew, and it is never saved.
    waits_unprotected: Option<String>,
    /// Tests only: how a start for [`TEST_LOGIN`] would have treated the sandbox.
    #[cfg(test)]
    would_start: Vec<Protection>,
    runner: runner::Runner,
    moving: moving::Moving,
    /// The asset responder lives exactly as long as the client it serves.
    child: Option<(Game, Option<Responder>)>,
    /// T771: the servers "Play locally" started; dropping it stops them when the client closes.
    local: Option<LocalRealm>,
    pending_local: Option<mpsc::Receiver<Result<(Game, Option<Responder>, LocalRealm), String>>>,
    /// Of the start in `pending_local`.
    start_watch: Arc<StartWatch>,
    /// Seconds until a start goes on that waits for a leftover lock (`own_world::wait_for_left_locks`).
    lock_wait: Arc<AtomicU64>,
    lock_told: bool,
    /// The player has heard that it takes longer.
    slow_told: bool,
    /// The last realm's servers, while they save and end.
    stopping: Option<std::thread::JoinHandle<()>>,
    /// The folder holding `server/` (the launcher's own), and where its releases come from.
    launcher_dir: Option<PathBuf>,
    release: ReleaseSource,
    packs: packs::Packs,
    server_job: Option<ServerJob>,
    launcher_update: Option<LauncherOffer>,
    launcher_update_rx: Option<mpsc::Receiver<Result<Option<(String, String)>, String>>>,
    update_asked: Option<Instant>,
    /// The version that the player put off with "Later": not offered again before the next start.
    update_later: Option<String>,
    /// A79: PLAY found no server and started its download; a successful install starts the realm.
    play_after_server: bool,
    message: String,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    capture_ok: Rc<Cell<bool>>,
    started: Instant,
    pub(crate) focus_targets: Vec<(FocusTarget, egui::Id)>,
    focus_play_on_start: bool,
    focus_play_requested: bool,
    test_vine_growth: Option<f32>,
    profiles: Vec<(String, String)>,
    patch_job: Option<PatchJob>,
    patch_progress: Arc<Mutex<Progress>>,
    patch_attempt: Option<PatchSelection>,
    patch_ready: Option<PatchSelection>,
    patch_preview: bool,
    /// L070: "Play locally" also hosts friends on `host_address` (this PC's LAN or VPN address).
    host: bool,
    host_choices: Vec<std::net::IpAddr>,
    host_address: Option<std::net::IpAddr>,
    /// L075: host on the internet (router port forwarding or a server host) at `host_public`.
    host_internet: bool,
    host_public: String,
    /// L070: the last PLAY stopped on a missing DirectX runtime; the installer link shows.
    directx_missing: bool,
    client_job: Option<ClientJob>,
    /// Only the launcher's managed client/ is unfinished, regardless of the selected folder.
    download_pending: bool,
    /// The last press on the download only warned of too little room.
    room_told: bool,
    download_preview: bool,
    admin_page: bool,
    staff: admin::Panel,
    hosted_reports: hosted_reports::HostedReports,
    parade: Option<f64>,
    sparkle: Option<(egui::Pos2, f64)>,
    advanced_open: bool,
    trail: download::Trail,
}

impl Launcher {
    pub(crate) fn new(
        cc: &eframe::CreationContext<'_>,
        screenshot: Option<PathBuf>,
        settings_page: bool,
        capture_ok: Rc<Cell<bool>>,
        focus_play_on_start: bool,
        test_vine_growth: Option<f32>,
    ) -> Result<Self, String> {
        let banner = load_banner(&cc.egui_ctx)?;
        theme::install(&cc.egui_ctx);
        let art = theme::UiArt::load(&cc.egui_ctx)?;
        let (controller, controller_status) = match Controller::new() {
            Ok(controller) => (Some(controller), "Connect a controller to navigate.".into()),
            Err(error) => (None, error),
        };
        Ok(Self {
            banner,
            art,
            servers: vec![Server {
                name: "Your own world".into(),
                address: "127.0.0.1:20042".into(),
                profile_id: String::new(),
                patch: PatchSource::default(),
            }],
            selected: 0,
            join_address: String::new(),
            join_broker: String::new(),
            join_broker_edited: false,
            join_identity: String::new(),
            join_handle: String::new(),
            join_own_name: String::new(),
            join_note: String::new(),
            join_public_key: None,
            join_preview: false,
            removing: None,
            client: String::new(),
            locale: String::new(),
            settings: LaunchSettings::default(),
            fit_window: false,
            first_size: false,
            unknown_told: false,
            room: None,
            original_files: false,
            interface_size: InterfaceSize::DEFAULT,
            settings_page,
            host_page: false,
            realm_popup: false,
            list_realm: false,
            test_realm: false,
            realm_name: String::new(),
            realm_description: String::new(),
            servers_page: false,
            modding: modding::Modding::default(),
            problem: problem::Problem::new(cc),
            shared_id: shared_id::SharedId::default(),
            age: age_gate::Age::default(),
            counting: counting::Counting::default(),
            browser: Vec::new(),
            browser_rx: None,
            browser_problems: Vec::new(),
            browser_search: String::new(),
            join_proof: None,
            strangers: strangers::Strangers::default(),
            list_warned: false,
            unlisted: None,
            book: book::Book::default(),
            directory_url: String::new(),
            announcer: None,
            announce_rx: None,
            join_open: false,
            ip_rx: None,
            prefs_saved: String::new(),
            fit_size: Vec2::ZERO,
            news_open: None,
            welcome_open: false,
            notes_preview: false,
            font_client: String::new(),
            game_font: false,
            news: Vec::new(),
            news_rx: None,
            controller_on: true,
            controller,
            controller_status,
            pending: None,
            child: None,
            local: None,
            pending_local: None,
            start_watch: Arc::default(),
            lock_wait: Arc::default(),
            lock_told: false,
            slow_told: false,
            stopping: None,
            launcher_dir: None,
            release: ReleaseSource::default(),
            packs: Default::default(),
            server_job: None,
            launcher_update: None,
            launcher_update_rx: None,
            update_asked: None,
            update_later: None,
            play_after_server: false,
            message: INTRO.into(),
            screenshot,
            screenshot_requested: false,
            capture_ok,
            started: Instant::now(),
            focus_targets: Vec::new(),
            focus_play_on_start,
            focus_play_requested: false,
            test_vine_growth,
            profiles: Vec::new(),
            patch_job: None,
            patch_progress: Arc::new(Mutex::new(Progress::default())),
            patch_attempt: None,
            patch_ready: None,
            patch_preview: false,
            host: false,
            host_choices: Vec::new(),
            host_address: None,
            host_internet: false,
            host_public: String::new(),
            directx_missing: false,
            approved: None,
            sandbox: true,
            starting: String::new(),
            unprotected: None,
            waits_unprotected: None,
            #[cfg(test)]
            would_start: Vec::new(),
            runner: runner::Runner::default(),
            moving: moving::Moving::default(),
            client_job: None,
            download_pending: false,
            room_told: false,
            download_preview: false,
            admin_page: false,
            staff: admin::Panel::default(),
            hosted_reports: Default::default(),
            parade: None,
            sparkle: None,
            advanced_open: false,
            trail: download::Trail::default(),
        })
    }

    fn start_release_checks(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.news_rx = Some(rx);
        let news_ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(release::fetch_news(8).unwrap_or_default());
            news_ctx.request_repaint();
        });
        if self.screenshot.is_none() {
            std::thread::spawn(|| {
                if let Ok(exe) = std::env::current_exe() {
                    release::remove_old_launcher(&exe);
                    release::refresh_licenses(&exe);
                }
            });
            self.look_for_update(ctx);
        }
    }

    fn look_for_update(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.launcher_update_rx = Some(rx);
        self.update_asked = Some(Instant::now());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(release::launcher_offer(
                &ReleaseSource::launcher(),
                env!("CARGO_PKG_VERSION"),
                &AtomicBool::new(false),
            ));
            ctx.request_repaint();
        });
    }

    /// A launcher that stays open hears of a new version too, but not of one the player has put off.
    fn look_again(&mut self, ctx: &egui::Context) {
        /// (R) A few times in a day.
        const EVERY: Duration = Duration::from_secs(4 * 3600);
        let Some(asked) = self.update_asked else { return };
        match EVERY.checked_sub(asked.elapsed()) {
            Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
            _ if self.launcher_update.is_none() && self.launcher_update_rx.is_none() => self.look_for_update(ctx),
            _ => (),
        }
    }

    fn own_selected(&self) -> bool {
        self.servers.get(self.selected).is_some_and(Server::is_local) && self.launcher_dir.is_some()
    }

    /// The player picks this server. The own world does not start by itself any more once its download ends.
    fn pick_server(&mut self, index: usize) {
        if index != self.selected {
            self.play_after_server = false;
        }
        self.selected = index;
    }

    /// The download of the own world stops, and what is here stays. PLAY goes on with it.
    fn pause_world(&mut self) {
        self.play_after_server = false;
        if let Some(job) = &self.server_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The PLAY button: the realm of this PC runs the bundled server, any other one only the client.
    fn play_selected(&mut self) {
        if self.own_selected() {
            self.play_locally();
        } else {
            self.play();
        }
    }

    fn play(&mut self) {
        self.play_with(false);
    }

    /// The server's mods are settled: the start that waited for them goes on. Its answer to
    /// "Play without protection?" still counts, but only for the realm it was given for.
    fn play_on(&mut self) {
        let realm = self.waits_unprotected.take();
        self.play_with(realm.is_some_and(|realm| realm == self.servers[self.selected].address));
    }

    /// The game started on someone's server: it goes to the recently played ones.
    fn note_played(&mut self) {
        let server = &self.servers[self.selected];
        if let Ok(profile) = auth::load_profile(&server.profile_id) {
            self.book.played(&profile, &server.address, &server.name, book::now());
        }
    }

    /// `unprotected`: the player answered that they will play this realm without the sandbox.
    fn play_with(&mut self, unprotected: bool) {
        // A screenshot run cannot prepare files or launch a child, even by pad.
        if self.screenshot.is_some()
            || self.update_installing()
            || self.pending.is_some()
            || self.modding.busy()
            || self.moving.busy()
            || self.child.is_some()
            || self.pending_local.is_some()
        {
            return;
        }
        // The own world does not start by itself any more once its download ends.
        if !self.own_selected() {
            self.play_after_server = false;
        }
        let server = &self.servers[self.selected];
        let own = server.is_local() && strangers::on_this_pc(&server.address);
        if !own && !self.age.allows(age_gate::Next::Play) {
            return;
        }
        if self.client_job.is_some() {
            self.message = "Return to Play to see or pause your download.".into();
            return;
        }
        if !self.patch_allows_play() {
            self.message = "Finish verifying the selected realm's patch before playing.".into();
            return;
        }
        if self.needs_client() {
            self.settings_page = false;
            self.servers_page = false;
            self.modding.page = false;
            self.problem.page = false;
            self.host_page = false;
            self.message = if self.client.trim().is_empty() {
                "Press DOWNLOAD CLIENT on the Play tab first.".into()
            } else {
                "The client folder has no FreeRealms.exe (moved or not downloaded). Choose it again, or download the client.".into()
            };
            return;
        }
        let client = PathBuf::from(&self.client);
        if self.needs_directx(&client) {
            return;
        }
        let locale = (!self.locale.trim().is_empty()).then(|| PathBuf::from(&self.locale));
        let server = &self.servers[self.selected];
        let address = server.address.clone();
        let profile_id = server.profile_id.trim().to_owned();
        // v0.3.3: a realm known only by its address has no login yet; finish joining it first.
        if profile_id.is_empty() && !strangers::on_this_pc(&address) {
            self.join_address = address.clone();
            self.join_identity.clear();
            self.join_broker = default_broker(&address);
            self.join_broker_edited = false;
            self.join_open = true;
            self.message =
                "Finish joining this realm: paste your host's join details and pick your name."
                    .into();
            self.join_note.clone_from(&self.message);
            return;
        }
        let mut offer = osfr_launcher::mods::Offer::default();
        if !profile_id.is_empty() {
            let profile = match saved_login(&profile_id) {
                Ok(profile) => profile,
                Err(error) => {
                    self.message = auth_error_message(error);
                    return;
                }
            };
            // Behind a tunnel the broker is on this PC, but the game still goes to a stranger.
            let peer = if strangers::on_this_pc(&profile.broker_endpoint) {
                &address
            } else {
                &profile.broker_endpoint
            };
            let identity = Some(profile.server_identity);
            if !self.strangers.may_connect(peer, identity, strangers::Next::Play) {
                return;
            }
            let mods = self.launcher_dir.clone().unwrap_or_default().join("mods");
            let agreed = self.modding.agreed(&profile.broker_endpoint, |broker, sender| {
                std::thread::spawn(move || {
                    sender.send(osfr_launcher::mods::offered(&broker).map(|offer| offer.without_own(&mods)))
                });
            });
            let Some(agreed) = agreed else {
                self.waits_unprotected = unprotected.then_some(address);
                self.message = "Asking the server which mods it uses...".into();
                return;
            };
            offer = agreed;
        }
        self.packs.server_has(&offer.things, self.launcher_dir.as_deref());
        let looks = self.mods_start(offer);
        let settings = self.fitted(self.settings);
        let on_this_pc = address
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|a| a.ip().is_loopback());
        let protection = match (self.sandbox && !unprotected, on_this_pc) {
            (false, _) => Protection::Off,
            (true, true) => Protection::Preferred,
            (true, false) => Protection::Required,
        };
        #[cfg(test)]
        if profile_id == TEST_LOGIN {
            self.would_start.push(protection);
            return;
        }
        let fixes = Choice { original: self.original_files, interface: self.interface_size };
        let content = self
            .launcher_dir
            .as_deref()
            .map(|root| LocalSettings::packaged(root).content);
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        self.starting = address.clone();
        self.message = starting("Preparing the game...");
        // One bounded preparation job; keep the window responsive during locale I/O.
        std::thread::spawn(move || {
            let prepared = osfr_launcher::room_to_play(&client)
                .and_then(|()| ready_to_run())
                .and_then(|()| prepare_client(&client, content.as_deref(), fixes, &looks));
            if let Err(error) = prepared {
                let _ = sender.send(Err(error));
                return;
            }
            let mut login: Box<dyn LoginProvider + Send> = Box::new(RealmLogin {
                profile_id,
                broker: None,
            });
            // L071: a hosted realm (login on 20042) takes portraits on its gateway port, 20041.
            let gateway = address
                .parse::<std::net::SocketAddr>()
                .ok()
                .filter(|login| login.port() == osfr_launcher::local::LOGIN_PORT)
                .map(|login| {
                    std::net::SocketAddr::new(login.ip(), osfr_launcher::local::GATEWAY_PORT)
                });
            let result = LaunchPlan::build(
                &client,
                &address,
                locale.as_deref(),
                settings,
                login.as_mut(),
            )
            .and_then(|plan| match gateway {
                Some(gateway) => plan.with_portrait_upload(gateway),
                None => Ok(plan),
            })
            .and_then(|plan| {
                let plan = plan.with_full_screen(platform::main_screen());
                plan.apply()?;
                plan.launch(protection, login)
            });
            let _ = sender.send(result);
        });
    }

    /// T771: start the server (`server/` beside the launcher), then PLAY against it. The first
    /// use, or a damaged install, downloads it from GitHub Releases first; A79: once it installs,
    /// `poll_server` starts the realm, so one press is enough.
    fn play_locally(&mut self) {
        if self.screenshot.is_some()
            || self.update_installing()
            || self.pending.is_some()
            || self.pending_local.is_some()
            || self.child.is_some()
            || self.moving.busy()
        {
            return;
        }
        if self.host && !self.age.allows(age_gate::Next::HostAndPlay) {
            return;
        }
        if self.client_job.is_some() {
            self.message = "Return to Play to see or pause your download.".into();
            return;
        }
        let Some(root) = self.launcher_dir.clone() else {
            self.message = "Could not find the launcher's folder.".into();
            return;
        };
        if self.server_job.is_some() {
            self.message =
                "Your own world is still being checked or downloaded. Try again in a moment.".into();
            return;
        }
        let mut local = LocalSettings::packaged(&root);
        if !local.missing().is_empty() {
            // A79: one press is enough. The realm starts by itself once the download installs.
            self.start_server_job(true);
            self.play_after_server = self.server_job.is_some();
            return;
        }
        local.test_realm = self.host
            && self.test_realm
            && osfr_launcher::local::server_release_at_least(&root, (0, 1, 7));
        local.mods = self.world_mods(&root);
        if self.host && self.host_internet {
            match self.host_public.trim().parse::<std::net::IpAddr>() {
                Ok(ip) if !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast() => {
                    local.host = Some(std::net::IpAddr::from([0, 0, 0, 0]));
                    local.public = Some(ip);
                    if self.list_realm && osfr_launcher::local::server_supports_listing(&root) {
                        local.listing_key = listing_key_path();
                    }
                }
                _ => {
                    self.message =
                        "Enter your public IP (search \"what is my IP\") to host on the internet."
                            .into();
                    return;
                }
            }
        } else if self.host {
            let Some(address) = self.host_address else {
                self.message = "No LAN or VPN address found to host on. Join a network (or start Tailscale) first.".into();
                return;
            };
            local.host = Some(address);
        }
        if self.needs_client() {
            self.settings_page = false;
            self.servers_page = false;
            self.modding.page = false;
            self.problem.page = false;
            self.host_page = false;
            self.message = if self.client.trim().is_empty() {
                "Press DOWNLOAD CLIENT on the Play tab first.".into()
            } else {
                "The client folder has no FreeRealms.exe (moved or not downloaded). Choose it again, or download the client.".into()
            };
            return;
        }
        let client = PathBuf::from(&self.client);
        if self.needs_directx(&client) {
            return;
        }
        let locale = (!self.locale.trim().is_empty()).then(|| PathBuf::from(&self.locale));
        let settings = self.fitted(self.settings);
        let protection = if self.sandbox {
            Protection::Preferred
        } else {
            Protection::Off
        };
        let fixes = Choice { original: self.original_files, interface: self.interface_size };
        let looks = self.mods_start(Default::default());
        let stopping = self.stopping.take();
        let new_world = self.runner.new_world.clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_local = Some(receiver);
        self.start_watch = Arc::default();
        self.slow_told = false;
        let watch = self.start_watch.clone();
        self.lock_wait = Arc::default();
        let wait = self.lock_wait.clone();
        self.starting = self.servers.iter().find(|s| s.is_local()).map(|s| s.address.clone()).unwrap_or_default();
        self.message = starting("Starting your own world...");
        // Before the thread runs: a launcher that closes at once must wait for the last servers too.
        let last = watch.servers();
        std::thread::spawn(move || {
            // The last servers still hold the ports and the characters.
            drop(stopping.map(std::thread::JoinHandle::join));
            drop(last);
            let cancelled = || watch.cancelled().map_err(|error| error.to_string());
            let ready = cancelled().and_then(|()| osfr_launcher::room_to_play(&root)).and_then(|()| ready_to_run()).and_then(|()| cancelled()).and_then(|()| {
                own_world::wait_for_left_locks(&root, &watch, &wait)?;
                watch.loading();
                let made = own_world::start(&root, new_world.load(Ordering::Relaxed));
                if osfr_launcher::bring::has_world(&root) {
                    new_world.store(false, Ordering::Relaxed); // made, or the player hears of the other one now
                }
                made
            });
            let mut servers = None;
            let done = ready.and_then(|()| cancelled()).and_then(|()| {
                start_local(&local, &client, locale.as_deref(), settings, fixes, protection, looks, &watch, &mut servers)
            });
            drop(sender.send(done)); // a realm in it that nobody takes stops here
            drop(servers);
        });
    }

    /// The servers of the local realm are still loading after a while, and the player has not cancelled.
    fn start_is_slow(&self) -> bool {
        self.pending_local.is_some()
            && (self.start_watch.slow() || self.lock_wait.load(Ordering::Relaxed) > 0 && !self.start_is_stopping())
    }

    /// The player pressed CANCEL, and the servers still save and end.
    fn start_is_stopping(&self) -> bool {
        self.pending_local.is_some() && self.start_watch.cancel.load(Ordering::Relaxed)
    }

    fn cancel_start(&mut self) {
        self.start_watch.cancel.store(true, Ordering::Relaxed);
        let loads = self.lock_wait.load(Ordering::Relaxed) == 0;
        self.message = if loads { "Stopping your world. It saves first, which takes a few seconds..." } else { "Stopping..." }.into();
    }

    /// Stop the local realm away from the window: its servers save first (`LocalRealm`'s `drop`).
    fn stop_local(&mut self, ctx: &egui::Context) {
        let Some(realm) = self.local.take() else { return };
        let ctx = ctx.clone();
        self.stopping = Some(std::thread::spawn(move || {
            drop(realm);
            ctx.request_repaint();
        }));
    }

    /// The game has started, but not with the interface size the player chose.
    fn tell_size_trouble(&mut self) {
        let trouble = size_trouble();
        let original = self.original_files || self.interface_size == InterfaceSize::ORIGINAL;
        let harmless = original && trouble == Some(osfr_launcher::client_fixes::UNKNOWN_PROGRAM);
        let told = std::mem::replace(&mut self.unknown_told, harmless);
        if let Some(trouble) = trouble.filter(|_| !(harmless && told)) {
            self.message = format!("The game started. {trouble}");
        }
    }

    /// The window size the game gets. In Wine it must fit the screen (`LaunchSettings::within`);
    /// Windows itself opens any size as asked.
    fn fitted(&self, settings: LaunchSettings) -> LaunchSettings {
        match self.room {
            Some(room) if platform::USES_WINE => settings.within(room.0, room.1),
            _ => settings,
        }
    }

    /// L070: stop before launch when the client's DirectX DLL is missing, and offer Microsoft's
    /// installer instead of a client that fails on start.
    fn needs_directx(&mut self, client: &Path) -> bool {
        self.directx_missing = osfr_launcher::directx_missing(client);
        if self.directx_missing {
            self.message = "Free Realms needs Microsoft's DirectX End-User Runtime (d3dx9_31.dll is missing). Install it, then press PLAY again.".into();
        }
        self.directx_missing
    }

    /// Install or update the local server from the latest GitHub release, off the UI thread.
    /// `force` re-verifies every file even when the installed release is current.
    fn start_server_job(&mut self, force: bool) {
        let Some(root) = self.launcher_dir.clone() else {
            return;
        };
        if self.screenshot.is_some() || self.update_installing() || self.server_job.is_some() || self.moving.busy() {
            return;
        }
        let had_server = LocalSettings::packaged(&root).missing().is_empty();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let (sender, result) = mpsc::channel();
        let (stopping, state, source) = (cancel.clone(), progress.clone(), self.release.clone());
        std::thread::spawn(move || {
            let outcome = release::sync(&root.join("server"), &source, force, &stopping, |p| {
                if let Ok(mut state) = state.lock() {
                    *state = p.clone();
                }
            });
            let _ = sender.send(outcome);
        });
        self.server_job = Some(ServerJob {
            cancel,
            result,
            progress,
            had_server,
            shown: String::new(),
            before: self.message.clone(),
            pace: Default::default(),
        });
    }

    fn idle_for_launcher_update(&self) -> bool {
        self.pending.is_none()
            && self.pending_local.is_none()
            && self.child.is_none()
            && self.local.is_none()
            && self.stopping.is_none()
            && !self.play_after_server
            && self.server_job.is_none()
            && self.client_job.is_none()
            && !self.runner.busy()
            && !self.moving.busy()
            && self.patch_job.is_none()
            && self.news_rx.is_none()
            && self.browser_rx.is_none()
            && self.ip_rx.is_none()
            && self.announce_rx.is_none()
    }

    fn update_installing(&self) -> bool {
        self.launcher_update.as_ref().is_some_and(|offer| {
            matches!(offer.state, UpdateState::Installing(_) | UpdateState::Restarting)
        })
    }

    fn show_update(&self) -> bool {
        self.launcher_update.is_some() && (self.update_installing() || self.idle_for_launcher_update())
    }

    fn start_launcher_update(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() || !self.idle_for_launcher_update() || self.update_installing() {
            return;
        }
        let Some(offer) = self.launcher_update.as_mut() else { return };
        let tag = offer.tag.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        offer.state = UpdateState::Installing(rx);
        std::thread::spawn(move || {
            let result = std::env::current_exe()
                .map_err(|e| format!("Could not locate the running launcher: {e}"))
                .and_then(|exe| release::update_launcher(
                    &ReleaseSource::launcher(),
                    &tag,
                    env!("CARGO_PKG_VERSION"),
                    &exe,
                    &AtomicBool::new(false),
                    |_| {},
                ))
                .and_then(|installed| installed.restart())
                .map(drop);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn poll_launcher_update(&mut self, ctx: &egui::Context) {
        let Some(offer) = self.launcher_update.as_mut() else { return };
        let UpdateState::Installing(job) = &offer.state else { return };
        let result = job.try_recv();
        // Don't terminate a worker in the middle of the verified swap or its rollback.
        if !matches!(result, Ok(Ok(()))) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let result = match result {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The update worker stopped.".into()),
        };
        offer.state = match result {
            Ok(()) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                UpdateState::Restarting
            }
            Err(error) => UpdateState::Failed(error),
        };
    }

    /// On start, check an already installed server. First-time installation waits for Play.
    fn check_server_on_start(&mut self) {
        let installed = self
            .launcher_dir
            .as_ref()
            .is_some_and(|root| LocalSettings::packaged(root).missing().is_empty());
        if installed {
            self.start_server_job(false);
        }
    }

    fn poll_server(&mut self) {
        let game_waits = self.server_job.is_some() && self.needs_client();
        let Some(job) = &mut self.server_job else {
            return;
        };
        let done = match job.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("The update worker stopped.".into())),
            Err(mpsc::TryRecvError::Empty) => None,
        };
        let progress = job.progress.lock().map(|p| p.clone()).unwrap_or_default();
        if progress.phase == "Downloading" {
            job.pace.note(self.started.elapsed().as_secs_f64(), progress.bytes_done);
        }
        let paused = done.is_some() && job.cancel.load(Ordering::Relaxed);
        let mut text = server_message(job.had_server, &progress, done.as_ref(), &job.pace).filter(|_| !paused);
        if self.client_job.is_some() && matches!(&done, Some(Ok(outcome)) if outcome.installed) {
            text = Some("Your own world is here. The game itself is still on its way.".into());
        }
        // Progress only rewrites the line while it still shows this job's own text; the final
        // result always lands. An up-to-date check puts back what was there before.
        let ours = job.shown.is_empty() || self.message == job.shown;
        match text {
            Some(text) if done.is_some() || (ours && text != self.message) => {
                job.shown = text.clone();
                self.message = text;
            }
            None if paused && self.client_job.is_none() && !game_waits => {
                self.message = match job.had_server {
                    true => "The update is paused. PLAY NOW! starts your world as it is.",
                    false => "Download paused, and what is here stays. PLAY NOW! goes on with it.",
                }
                .into();
            }
            None if ours && !paused => self.message = job.before.clone(),
            _ => (),
        }
        if let Some(result) = done {
            self.server_job = None;
            // A79: the press that started the download now starts the realm, if the install took.
            let play = std::mem::take(&mut self.play_after_server);
            let installed = self
                .launcher_dir
                .as_ref()
                .is_some_and(|root| LocalSettings::packaged(root).missing().is_empty());
            if play && result.is_ok() && installed {
                self.play_locally(); // not while another game runs
            }
            // Resumed before the paused one had ended.
            if paused && self.client_job.as_ref().is_some_and(|job| !job.cancel.load(Ordering::Relaxed)) {
                self.bring_own_world();
            }
        }
    }

    /// Too little room for the game, as far as the system says: a Mac leaves out what it can free by itself. So the
    /// first press only warns, and the second goes on.
    fn warns_of_room(&mut self, root: &Path, free: Option<u64>) -> bool {
        // (R) The own world comes along, under 1 GB, less what an earlier try left.
        let world = self.own_world_missing();
        let extra = if world { 1_000_000_000_u64.saturating_sub(patch::size_of(&root.join("server").join(release::STAGE))) } else { 0 };
        let extra = extra + osfr_launcher::wine::room_to_come();
        let needs = patch::client_needs(&root.join("client"), extra).unwrap_or(0);
        let short = free.filter(|free| *free < needs);
        self.room_told = short.is_some() && !self.room_told;
        if let Some(free) = short.filter(|_| self.room_told) {
            let who = if extra > 0 { "The game and what comes with it need" } else { "The game needs" };
            self.message = format!("{who} about {:.1} GB free on this disk; you have {:.1} GB. Press again to download anyway.", (needs as f64 / 1e8).ceil() / 10.0, (free as f64 / 1e8).floor() / 10.0);
        }
        self.room_told
    }

    /// L070: download (or repair) the client into the managed `client/` folder from the
    /// community host; the client folder setting points there once every file checks out.
    fn start_client_download(&mut self) {
        let Some(root) = self.launcher_dir.clone() else {
            return;
        };
        if self.screenshot.is_some()
            || self.update_installing()
            || self.client_job.is_some()
            || self.patch_active()
            || self.pending.is_some()
            || self.pending_local.is_some()
            || self.child.is_some()
            || self.play_after_server
        {
            return;
        }
        let folder = root.join("client");
        let free = folder.ancestors().find(|path| path.exists()).and_then(platform::free_space);
        if self.warns_of_room(&root, free) {
            return;
        }
        // A partial install can contain FreeRealms.exe long before the assets land.
        self.download_pending = true;
        self.patch_attempt = None;
        self.patch_ready = None;
        self.save_prefs();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let (sender, result) = mpsc::channel();
        let (target, stopping, state) = (folder.clone(), cancel.clone(), progress.clone());
        std::thread::spawn(move || {
            let mut update = |p: &Progress| {
                if let Ok(mut state) = state.lock() {
                    *state = p.clone();
                }
            };
            // Owner 2026-11-04: every game asset is installed now, none streamed in play.
            let outcome = patch::download_client(&target, &stopping, &mut update).map(|client| {
                osfr_launcher::card_art::accept_pack(&target);
                let assets = if client.includes_assets {
                    Ok(PatchReport::default())
                } else {
                    full_assets::install(&target, &stopping, &mut update)
                };
                update(&Progress {
                    phase: "Finishing",
                    ..Default::default()
                });
                // Owner 2026-11-05: the files the community host lacks come from our bucket. PLAY
                // tries again if this one fails.
                if let Err(error) = osfr_launcher::fill::install(&target, &stopping) {
                    log::warn!("extra game files: {error}");
                }
                if let Err(error) = osfr_launcher::card_art::fetch_art(&target, &stopping) {
                    log::warn!("card art: {error}");
                }
                (client, assets)
            });
            let _ = sender.send(outcome);
        });
        self.message = INTRO.into();
        self.client_job = Some(ClientJob {
            folder,
            cancel,
            result,
            progress,
        });
        release::GENTLE.store(true, Ordering::Relaxed);
        self.bring_own_world();
    }

    fn own_world_missing(&self) -> bool {
        self.launcher_dir.as_ref().is_some_and(|root| !LocalSettings::packaged(root).missing().is_empty())
    }

    /// With the game comes the player's own world, so that PLAY NOW! means play. Not while characters from another
    /// install may still come in, with their server. PLAY gets it otherwise.
    fn bring_own_world(&mut self) {
        if self.own_world_missing() && !self.runner.busy() && !self.runner.offering() {
            self.start_server_job(true);
        }
    }

    fn poll_client(&mut self) {
        let Some(job) = &self.client_job else {
            return;
        };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The download stopped. Resume to continue.".into())
            }
        };
        release::GENTLE.store(false, Ordering::Relaxed);
        let folder = job.folder.to_string_lossy();
        let world = !self.own_world_missing();
        self.message = if job.cancel.load(Ordering::Relaxed) {
            "Download paused. Your files are saved.".into()
        } else {
            match outcome {
                Ok((_, Ok(_))) if client_folder_ok(&folder) => {
                    self.client = folder.into_owned();
                    self.download_pending = false;
                    match &mut self.server_job {
                        Some(server) => {
                            // Its own words come after these.
                            server.shown = "The game is here. Your own world is still on its way.".into();
                            server.shown.clone()
                        }
                        None if world => "Ready to play!".into(),
                        None => "The game is here. Your own world is not yet: PLAY NOW! downloads it, then starts.".into(),
                    }
                }
                Ok((_, Ok(_))) => "FreeRealms.exe is missing. Resume to check the download.".into(),
                Ok((_, Err(error))) | Err(error) => error.replace("Try again.", "Try again; it continues where it stopped."),
            }
        };
        self.client_job = None;
        self.save_prefs();
    }

    fn needs_client(&self) -> bool {
        if !client_folder_ok(&self.client) {
            return true;
        }
        self.download_pending && self.launcher_dir.as_ref().is_some_and(|root| {
            let selected = Path::new(self.client.trim());
            let managed = root.join("client");
            // A different spelling or a junction to the unfinished folder isn't another install.
            selected == managed || matches!(
                (selected.canonicalize(), managed.canonicalize()),
                (Ok(a), Ok(b)) if a == b
            )
        })
    }

    fn patch_selection(&self) -> PatchSelection {
        (
            self.client.trim().to_owned(),
            self.selected,
            self.servers[self.selected].patch.clone(),
        )
    }

    fn patch_allows_play(&self) -> bool {
        self.patch_job.is_none()
            && !self.patch_preview
            && (self.servers[self.selected]
                .patch
                .manifest_url
                .trim()
                .is_empty()
                || self.patch_ready.as_ref() == Some(&self.patch_selection()))
    }

    fn patch_active(&self) -> bool {
        self.patch_job.is_some() || self.patch_preview
    }

    /// The servers joined before, also by launchers up to 0.4, which forgot them on closing: the
    /// logins are on this PC.
    fn restore_servers(&mut self, logins: Vec<auth::Profile>) {
        for (profile, address) in self.book.logins(logins) {
            self.book.know(&profile);
            let joined = JoinedRealm { profile, address, public_key: String::new() };
            register_joined_profile(&joined, &mut self.servers, &mut self.profiles);
        }
    }

    /// The realm this row stands for can be taken off the list: never the own world, and only while that is there to
    /// go back to.
    fn removable(&self, index: usize) -> bool {
        self.servers.get(index).is_some_and(|server| !server.is_local() && !server.profile_id.is_empty())
            && self.servers.iter().any(Server::is_local)
    }

    fn remove_server(&mut self, index: usize, profile_id: &str) {
        if !self.removable(index) || self.servers[index].profile_id != profile_id {
            return;
        }
        self.servers.remove(index);
        self.book.remove(profile_id);
        self.pick_server(self.servers.iter().position(Server::is_local).unwrap_or(0));
    }

    /// Put a joined server in this run's list; the oldest one makes room.
    fn add_server(&mut self, joined: &JoinedRealm) {
        while self.servers.len() >= 16 {
            self.servers.remove(1);
        }
        let index = register_joined_profile(joined, &mut self.servers, &mut self.profiles);
        self.pick_server(index);
        let name = self.servers[self.selected].name.clone();
        self.book.joined(&joined.profile, &joined.address, &name);
    }

    /// Go on with the login this PC already has there. A second key for the same name would lock
    /// the player out of their own character.
    fn reuse_login(&mut self, identity: [u8; 32]) -> bool {
        let handle = self.join_handle.trim();
        let Some(mut profile) = book::login(auth::profiles(), &self.book, identity, handle) else {
            return false;
        };
        let broker = self.join_broker.trim();
        if profile.broker_endpoint != broker && osfr_launcher::validate_endpoint(broker).is_ok() {
            // The host moved: same server, new address.
            profile.broker_endpoint = broker.to_owned();
            if let Err(error) = auth::move_broker(&profile.id, broker) {
                self.message = auth_error_message(error);
                return false;
            }
        }
        self.servers.retain(|s| s.profile_id != profile.id);
        let address = self.join_address.trim().to_owned();
        self.add_server(&JoinedRealm { profile, address, public_key: String::new() });
        true
    }

    fn create_join_profile(&mut self) {
        if !self.age.allows(age_gate::Next::CreateKey) {
            return;
        }
        let profile_id = next_profile_id(&self.profiles);
        match create_join_profile_with(
            self.join_address.trim(),
            self.join_broker.trim(),
            self.join_identity.trim(),
            self.join_handle.trim(),
            &profile_id,
            auth::new_key,
            auth::save_profile,
        ) {
            Ok(joined) => {
                self.add_server(&joined);
                self.join_public_key = Some(joined.public_key);
                self.message =
                    "Key created. Send the public key shown here to your host for enrollment."
                        .into();
            }
            Err(error) => self.message = error,
        }
    }

    pub(crate) fn load_join_preview(&mut self) {
        self.settings_page = true;
        self.advanced_open = true;
        self.join_preview = true;
        self.join_address = "192.0.2.42:20042".into();
        self.join_broker = default_broker(&self.join_address);
        self.join_broker_edited = false;
        self.join_identity =
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into();
        self.join_handle = "your_handle".into();
        self.join_public_key = Some("ab".repeat(32));
        self.message = "Preview only. No key or profile was written.".into();
    }

    fn start_patch(&mut self) {
        if self.screenshot.is_some()
            || self.update_installing()
            || self.patch_job.is_some()
            || self.client_job.is_some()
            || self.pending_local.is_some()
            || (self.download_pending && self.needs_client())
            || self.pending.is_some()
            || self.child.is_some()
        {
            return;
        }
        let selection = self.patch_selection();
        self.patch_ready = None;
        self.patch_attempt = Some(selection.clone());
        let (client, _, source) = selection.clone();
        if client.is_empty() || source.manifest_url.is_empty() {
            self.message = "Set the client folder, patch URL and trusted SHA-256 pin first.".into();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let stopping = cancel.clone();
        let state = self.patch_progress.clone();
        if let Ok(mut progress) = state.lock() {
            *progress = Progress::default();
        }
        let (sender, result) = mpsc::channel();
        self.patch_job = Some(PatchJob {
            selection,
            cancel,
            result,
        });
        self.message = "Checking the selected realm's pinned patch manifest...".into();
        std::thread::spawn(move || {
            let result = patch::repair(Path::new(&client), &source, &stopping, |progress| {
                if let Ok(mut state) = state.lock() {
                    *state = progress.clone();
                }
            });
            let _ = sender.send(result);
        });
    }

    fn poll_patch(&mut self) {
        if let Some(job) = &self.patch_job {
            // Changing the target while downloading must never mark another
            // realm or folder ready. Cancel the old job before starting another.
            if job.selection != self.patch_selection() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            match job.result.try_recv() {
                Ok(result) => {
                    let selection = job.selection.clone();
                    let was_cancelled = job.cancel.load(Ordering::Relaxed);
                    self.patch_job = None;
                    match result {
                        Ok(report) if !was_cancelled && selection == self.patch_selection() => {
                            self.patch_ready = Some(selection);
                            self.message = format!(
                                "Client verified. Repaired {} files ({} bytes downloaded).",
                                report.files_downloaded, report.bytes_downloaded
                            );
                        }
                        Ok(_) => {
                            self.message =
                                "Patching cancelled. Verify the selected client again.".into()
                        }
                        Err(error) => self.message = error,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.patch_job = None;
                    self.message = "Patch worker stopped. Verify and repair to retry.".into();
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        let selection = self.patch_selection();
        if self.patch_job.is_none()
            && !selection.0.is_empty()
            && !selection.2.manifest_url.is_empty()
            && selection.2.manifest_sha256.len() == 64
            && self.patch_attempt.as_ref() != Some(&selection)
        {
            self.start_patch();
        }
    }

    fn patch_progress_ui(&mut self, ui: &mut egui::Ui) {
        let progress = self
            .patch_progress
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default();
        if self.patch_active() {
            ui.horizontal(|ui| {
                let cancel = theme::button(
                    ui,
                    &self.art,
                    "Cancel",
                    Vec2::new(96.0, 36.0),
                    !self.patch_preview,
                    theme::ButtonSkin::Standard,
                );
                self.record_focus(FocusTarget::CancelPatch, &cancel);
                if cancel.clicked() {
                    if let Some(job) = &self.patch_job {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                }
                let fraction = if progress.bytes_total > 0 {
                    progress.bytes_done as f32 / progress.bytes_total as f32
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(ui.available_width())
                        .desired_height(24.0)
                        .fill(Color32::from_rgb(83, 211, 159))
                        .text(
                            // One short line: a file's name made it wrap.
                            RichText::new(format!("{}   {}", progress.phase, download::amount(progress.bytes_done, progress.bytes_total)))
                            .size(13.0)
                            .color(Color32::from_rgb(10, 42, 46)),
                        ),
                );
            });
        } else if self.patch_ready.as_ref() == Some(&self.patch_selection()) {
            ui.small("Patch verified. Ready to play.");

        } else {
            ui.small("Patch required. Use Verify and repair in Advanced settings.");
        }
    }

    fn record_focus(&mut self, target: FocusTarget, response: &egui::Response) {
        self.focus_targets.push((target, response.id));
    }

    fn focus_target(&self, ctx: &egui::Context, target: FocusTarget) {
        if let Some((_, id)) = self.focus_targets.iter().find(|(item, _)| *item == target) {
            ctx.memory_mut(|memory| memory.request_focus(*id));
        }
    }

    fn move_controller_focus(&self, ctx: &egui::Context, forward: bool) {
        let current = ctx.memory(|memory| {
            self.focus_targets
                .iter()
                .position(|(_, id)| memory.has_focus(*id))
        });
        if let Some(next) = next_focus_index(current, self.focus_targets.len(), forward) {
            let id = self.focus_targets[next].1;
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }

    fn navigation(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let actions = self
            .controller
            .as_mut()
            .map(|pad| pad.poll(self.controller_on, focused))
            .unwrap_or_default();
        if let Some(pad) = &self.controller {
            self.controller_status = if !self.controller_on {
                "Controller navigation off."
            } else if pad.connected {
                "Controller connected."
            } else {
                "No controller connected. Keyboard and mouse are ready."
            }
            .into();
        }
        self.navigate(ctx, actions);
    }

    fn navigate(&mut self, ctx: &egui::Context, actions: Vec<Navigation>) {
        let modal = self.show_update();
        // A window is open: nothing here may reach the page behind it.
        let window = ctx.memory(|memory| memory.top_modal_layer().is_some());
        for action in actions {
            match action {
                Navigation::Previous | Navigation::Next | Navigation::Left | Navigation::Right => {
                    if modal || window || self.admin_page {
                        let direction = if matches!(action, Navigation::Next | Navigation::Right) {
                            egui::FocusDirection::Next
                        } else {
                            egui::FocusDirection::Previous
                        };
                        ctx.memory_mut(|m| m.move_focus(direction));
                        continue;
                    }
                    self.move_controller_focus(
                        ctx,
                        matches!(action, Navigation::Next | Navigation::Right),
                    );
                }
                Navigation::Back | Navigation::Settings if modal => {
                    if !self.update_installing() {
                        self.launcher_update = None;
                    }
                    return;
                }
                // The window answers it as it does on the keyboard.
                Navigation::Back if window => ctx.input_mut(|i| {
                    i.events.push(egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }),
                Navigation::Settings if window => (),
                Navigation::Back => {
                    self.admin_page = false;
                    self.settings_page = false;
                    self.focus_target(ctx, FocusTarget::RealmsTab);
                }
                Navigation::Settings => {
                    self.admin_page = false;
                    self.settings_page = !self.settings_page;
                    self.focus_target(
                        ctx,
                        if self.settings_page {
                            FocusTarget::SettingsTab
                        } else {
                            FocusTarget::RealmsTab
                        },
                    );
                }
                Navigation::Confirm => {
                    // egui's existing Space activation handles the focused widget.
                    ctx.input_mut(|i| {
                        for pressed in [true, false] {
                            i.events.push(egui::Event::Key {
                                key: egui::Key::Space,
                                physical_key: None,
                                pressed,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    });
                }
            }
        }
        if !modal && !window && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.admin_page = false;
            self.settings_page = false;
        }
    }

    /// Settings: ask the typed broker for its identity, once the player accepts contacting it.
    pub(crate) fn ask_identity(&mut self) {
        if !self.age.allows(age_gate::Next::AskIdentity) {
            return;
        }
        if realm_address(&self.join_broker).is_none() {
            self.message = BAD_ADDRESS.into();
            return;
        }
        let next = strangers::Next::AskIdentity;
        if !self.strangers.may_connect(&self.join_broker, None, next) {
            return;
        }
        // ponytail: one bounded exchange (2 s connect, 3 s reply) on the UI thread.
        match auth::fetch_identity(&self.join_broker) {
            Ok(identity) => {
                if !self.strangers.may_connect(&self.join_broker, Some(identity), next) {
                    return;
                }
                self.join_identity = identity.iter().map(|b| format!("{b:02x}")).collect();
                self.join_public_key = None;
                self.message = format!(
                    "The realm answered with fingerprint {}. Check it matches the one your host sees.",
                    short_fingerprint(&identity)
                );
            }
            Err(error) => self.message = auth_error_message(error),
        }
    }

    pub(crate) fn join_realm_ui(&mut self, ui: &mut egui::Ui, compact: bool) {
        ui.label(
            RichText::new("Join a realm").font(theme::display(if compact { 22.0 } else { 25.0 })),
        );
        ui.small("Get the realm address from your host, then ask the realm for its identity or paste the one they send.");
        let height = if compact { 34.0 } else { 40.0 };
        let address = theme::text_field(
            ui,
            &self.art,
            &mut self.join_address,
            "Realm address, for example 192.0.2.42:20042",
            Vec2::new(ui.available_width(), height),
            261,
        );
        self.record_focus(FocusTarget::JoinAddress, &address);
        if address.changed() && !self.join_broker_edited {
            self.join_broker = default_broker(&self.join_address);
        }
        let broker = theme::text_field(
            ui,
            &self.art,
            &mut self.join_broker,
            "Login broker, for example 10.0.0.5:20043",
            Vec2::new(ui.available_width(), height),
            261,
        );
        self.record_focus(FocusTarget::JoinBroker, &broker);
        if broker.changed() {
            self.join_broker_edited = !self.join_broker.trim().is_empty();
        }
        let identity = theme::text_field(
            ui,
            &self.art,
            &mut self.join_identity,
            "Server identity (64 hexadecimal digits, from host)",
            Vec2::new(ui.available_width(), height),
            64,
        );
        self.record_focus(FocusTarget::JoinIdentity, &identity);
        if address.changed() || broker.changed() || identity.changed() {
            self.join_public_key = None;
        }
        // L070 trust on first use: the player compares the fingerprint with the host's.
        let ask = egui::Button::new("Ask the realm for its identity");
        if ui.add_enabled(self.screenshot.is_none(), ask).clicked() {
            self.ask_identity();
        }
        if let Some(identity) = parse_server_identity(&self.join_identity) {
            ui.small(format!(
                "Short fingerprint to compare: {}",
                short_fingerprint(&identity)
            ));
        } else {
            ui.small("Paste the host's 64-digit server identity to see its fingerprint.");
        }
        let handle = theme::text_field(
            ui,
            &self.art,
            &mut self.join_handle,
            "Your account handle (3-32 letters, digits, _ or -)",
            Vec2::new(ui.available_width(), height),
            32,
        );
        self.record_focus(FocusTarget::JoinHandle, &handle);
        if handle.changed() {
            self.join_public_key = None;
        }
        let create = theme::button(
            ui,
            &self.art,
            "Create my key",
            Vec2::new(178.0, if compact { 38.0 } else { 42.0 }),
            self.screenshot.is_none() && self.servers.len() < 16,
            theme::ButtonSkin::Standard,
        );
        self.record_focus(FocusTarget::CreateKey, &create);
        if create.clicked() {
            self.create_join_profile();
        }
        if let Some(public_key) = self.join_public_key.clone() {
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 102.0).max(120.0);
                theme::read_only_text_field(
                    ui,
                    &self.art,
                    &public_key,
                    "Your public key",
                    Vec2::new(field_width, height),
                );
                let copy = theme::button(
                    ui,
                    &self.art,
                    "Copy",
                    Vec2::new(92.0, if compact { 38.0 } else { 42.0 }),
                    true,
                    theme::ButtonSkin::Standard,
                );
                self.record_focus(FocusTarget::CopyPublicKey, &copy);
                if copy.clicked() {
                    copy_public_key(&public_key, |text| ui.ctx().copy_text(text));
                    self.message = "Public key copied. Send it to your host for enrollment.".into();
                }
            });
            ui.small("An open realm makes your account on your first PLAY. If your host lists players, send them this key.");
            if self.join_preview {
                ui.small("Example only: a real profile is saved on this computer and appears in PLAY.");
            } else {
                ui.small("Your profile is saved on this computer and appears in the PLAY login list.");
            }
        }
        ui.small("Login goes to your host's broker at their realm address: on a LAN, a VPN or the internet.");
        ui.add_space(4.0);
        ui.separator();
    }

    fn interface_size_ui(&mut self, ui: &mut egui::Ui, title: impl Fn(&mut egui::Ui, &str)) {
        ui.horizontal(|ui| {
            title(ui, "Interface size");
            if let Some(trouble) = size_trouble() {
                ui.small(trouble);
                return;
            }
            ui.small(if self.original_files {
                "The original game files are on, so it stays original."
            } else if self.interface_size == InterfaceSize::AUTOMATIC {
                "Buttons and text keep their size in large game windows."
            } else {
                "Used at the next PLAY, smaller if the window has no room."
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (size, label) in InterfaceSize::STEPS {
                let skin = theme::ButtonSkin::Tab { selected: self.interface_size == size };
                let wide = if size.percent() > 100 { 76.0 } else { 112.0 };
                let step = theme::button(ui, &self.art, label, Vec2::new(wide, 38.0), !self.original_files, skin);
                self.record_focus(FocusTarget::InterfaceSize(size.percent()), &step);
                if step.clicked() {
                    self.interface_size = size;
                }
            }
        });
    }

    /// The same setting in a small window, where the row above has no room: one button that goes to the next step.
    fn interface_size_button(&mut self, ui: &mut egui::Ui) {
        let steps = InterfaceSize::STEPS;
        let at = steps.iter().position(|(size, _)| *size == self.interface_size).unwrap_or(0);
        let label = format!("Interface size: {}", self.interface_size.label());
        let step = theme::button(ui, &self.art, &label, Vec2::new(250.0, 38.0), !self.original_files, theme::ButtonSkin::Standard);
        self.record_focus(FocusTarget::InterfaceSize(0), &step);
        if step.clicked() {
            self.interface_size = steps[(at + 1) % steps.len()].0;
        }
    }

    pub(crate) fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let compact = ui.ctx().content_rect().height() < 740.0;
        let gap = if compact { 3.0 } else { 12.0 };
        ui.spacing_mut().item_spacing.y = if compact { 3.0 } else { 6.0 };
        let title = |ui: &mut egui::Ui, text: &str| {
            ui.label(
                RichText::new(text)
                    .font(theme::display(22.0))
                    .color(Color32::from_rgb(255, 231, 153)),
            );
        };
        if !compact {
            theme::heading(ui, "Game settings", "");
            ui.add_space(gap);
        }
        title(ui, "Window size");
        let field = if compact { 64.0 } else { 84.0 };
        ui.horizontal_wrapped(|ui| {
            let width = ui.add_sized(
                Vec2::new(field, 36.0),
                egui::DragValue::new(&mut self.settings.width)
                    .range(640..=7680)
                    .suffix(" px"),
            );
            self.record_focus(FocusTarget::WindowWidth, &width);
            theme::focus_outline(ui, &width);
            ui.label("x");
            let height = ui.add_sized(
                Vec2::new(field, 36.0),
                egui::DragValue::new(&mut self.settings.height)
                    .range(480..=4320)
                    .suffix(" px"),
            );
            self.record_focus(FocusTarget::WindowHeight, &height);
            theme::focus_outline(ui, &height);
            if width.changed() || height.changed() {
                self.settings.fill = false;
            }
            let fill = theme::button(
                ui,
                &self.art,
                "Fill the screen",
                Vec2::new(134.0, 38.0),
                true,
                theme::ButtonSkin::Tab { selected: self.settings.fill },
            );
            self.record_focus(FocusTarget::FillScreen, &fill);
            if fill.clicked() {
                self.settings.fill = !self.settings.fill;
            }
            for (target, label, width, height) in [
                (FocusTarget::ResolutionSmall, "1024 x 768", 1024, 768),
                (FocusTarget::ResolutionLarge, "1280 x 720", 1280, 720),
                (FocusTarget::ResolutionHuge, "1600 x 1000", 1600, 1000),
            ] {
                if compact && target == FocusTarget::ResolutionSmall {
                    continue; // no room, and the shop's close button is off screen at this size
                }
                let size = LaunchSettings { width, height, fill: false };
                let preset = theme::button(
                    ui,
                    &self.art,
                    label,
                    Vec2::new(if width == 1600 { 134.0 } else { 118.0 }, 38.0),
                    self.fitted(size) == size,
                    theme::ButtonSkin::Standard,
                );
                self.record_focus(target, &preset);
                if preset.clicked() {
                    self.settings = size;
                }
            }
        });
        let fitted = self.fitted(self.settings);
        if fitted != self.settings && !fitted.fill {
            ui.small(format!("Too large for this screen: the game will open at {} x {}.", fitted.width, fitted.height));
        }
        ui.add_space(gap);
        if !compact {
            self.interface_size_ui(ui, title);
            ui.add_space(gap);
            title(ui, "Controls");
        }
        let controller = ui
            .checkbox(
                &mut self.controller_on,
                "Use a controller to navigate the launcher",
            )
            .on_hover_text("D-pad: move    A: select    B: back    Start: settings");
        self.record_focus(FocusTarget::ControllerToggle, &controller);
        theme::focus_outline(ui, &controller);
        if compact {
            // Beside it, without making the line higher.
            let beside = egui::Rect::from_min_max(
                controller.rect.right_top() + Vec2::new(12.0, -7.0),
                egui::pos2(ui.max_rect().right(), controller.rect.bottom()),
            );
            self.interface_size_button(&mut ui.new_child(egui::UiBuilder::new().max_rect(beside)));
        }
        if self.controller_on && !compact {
            ui.small(&self.controller_status);
        }
        ui.add_space(gap);
        title(ui, "Game folder");
        if self.client_job.is_some() {
            ui.label("Downloading your game. Return to Play to see progress or pause.");
        } else {
            let client = theme::text_field(
                ui,
                &self.art,
                &mut self.client,
                "Already installed? Paste the folder containing FreeRealms.exe",
                Vec2::new(ui.available_width(), 40.0),
                32768,
            );
            self.record_focus(FocusTarget::ClientFolder, &client);
            if self.client.trim().is_empty() {
                if !compact {
                    ui.small("For a new install, choose Download Client on the Play tab.");
                }
            } else if self.needs_client() {
                ui.small("Choose a complete game folder or return to Play to finish downloading.");
            } else {
                ui.small("Game found. Your settings are saved automatically.");
            }
        }
        ui.add_space(gap);
        // One line for a player who is not counted, in sight without scrolling; a switch and its text for the others.
        let young = self.age.solo_only();
        if young {
            self.count_settings(&ui.ctx().clone(), ui, gap);
        }
        self.wine_settings(ui, gap);
        if !young {
            self.count_settings(&ui.ctx().clone(), ui, gap);
        }
        ui.horizontal(|ui| {
            let back = theme::button(
                ui,
                &self.art,
                "Back to Play",
                Vec2::new(176.0, 44.0),
                true,
                theme::ButtonSkin::Standard,
            );
            self.record_focus(FocusTarget::Back, &back);
            if back.clicked() {
                self.settings_page = false;
                self.host_page = false;
                self.servers_page = false;
                self.modding.page = false;
                self.problem.page = false;
            }
    
            let label = if self.advanced_open {
                "−   Advanced settings"
            } else {
                "+   Advanced settings"
            };
            let toggle = ui.add(
                egui::Button::new(
                    RichText::new(label)
                        .font(theme::display(19.0))
                        .color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(53, 46, 99))
                .corner_radius(8)
                .min_size(Vec2::new(ui.available_width(), 40.0)),
            );
            self.record_focus(FocusTarget::Advanced, &toggle);
            if toggle.clicked() {
                self.advanced_open = !self.advanced_open;
                if self.advanced_open {
                    toggle.scroll_to_me_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                }
            }
        });
        if !self.advanced_open {
            return;
        }
        ui.add_space(gap);
        self.join_realm_ui(ui, compact);
        let field_height = if compact { 34.0 } else { 42.0 };
        if !self.needs_client() && self.launcher_dir.is_some() {
            let idle = self.screenshot.is_none()
                && self.child.is_none()
                && self.client_job.is_none()
                && !self.patch_active()
                && self.pending.is_none()
                && self.pending_local.is_none();
            if ui
                .add_enabled(idle, egui::Button::new("Repair downloaded client"))
                .clicked()
            {
                self.start_client_download();
                self.settings_page = false;
            }
        }
        if !self.needs_client() {
            let folder = Path::new(self.client.trim());
            let idle = self.screenshot.is_none() && self.child.is_none() && self.client_job.is_none()
                && !self.patch_active() && self.pending.is_none() && self.pending_local.is_none();
            ui.add_enabled_ui(idle, |ui| {
                if osfr_launcher::gm_tools::installed(folder) && ui.button("Remove legacy GM overlay").clicked() {
                    self.message = match osfr_launcher::gm_tools::remove(folder) {
                        Ok(()) => "Legacy GM overlay removed.".into(),
                        Err(error) => error,
                    };
                }
                if ui.button("Add admin wheel labels").clicked() {
                    self.message = match osfr_launcher::gm_tools::add_wheel_labels(folder) {
                        Ok(0) => "Admin wheel labels are already installed.".into(),
                        Ok(_) => "Admin wheel labels added.".into(),
                        Err(error) => error,
                    };
                }
            });
        }
        let original = ui
            .checkbox(&mut self.original_files, "Use the original game files")
            .on_hover_text(
                "Undoes the launcher's fixes to the shop and chat the next time you press PLAY.",
            );
        self.record_focus(FocusTarget::OriginalFiles, &original);
        theme::focus_outline(ui, &original);
        ui.add_space(8.0);
        ui.checkbox(
            &mut self.sandbox,
            if platform::USES_WINE {
                "Ask before playing on someone else's server without a sandbox (recommended)"
            } else {
                "Run the game in a protective sandbox (recommended)"
            },
        )
        .on_hover_text(if platform::USES_WINE {
            "The sandbox that keeps the game away from your files exists only in Windows. In Wine, a hostile server could use a flaw in this old game to reach your files."
        } else { "Keeps the game away from your files and other programs, in case a server is hostile. Turn it off only if the game will not start, and then only play on servers whose host you know." });
        self.shared_id.settings(ui, &mut self.age);
        ui.add_space(8.0);
        ui.label(RichText::new("Language and realm updates").font(theme::display(22.0)));
        let locale = theme::text_field(
            ui,
            &self.art,
            &mut self.locale,
            "Locale overlay folder (optional)",
            Vec2::new(ui.available_width(), field_height),
            32768,
        );
        self.record_focus(FocusTarget::LocaleFolder, &locale);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 8.0) / 2.0;
            let field = theme::text_field(
                ui,
                &self.art,
                &mut self.servers[self.selected].patch.manifest_url,
                "Patch manifest URL (this computer only)",
                Vec2::new(width, field_height),
                2048,
            );
            self.record_focus(FocusTarget::PatchUrl, &field);
            let mut mirror = self.servers[self.selected]
                .patch
                .mirror_url
                .clone()
                .unwrap_or_default();
            let field = theme::text_field(
                ui,
                &self.art,
                &mut mirror,
                "Mirror manifest URL (optional)",
                Vec2::new(width, field_height),
                2048,
            );
            self.servers[self.selected].patch.mirror_url = (!mirror.is_empty()).then_some(mirror);
            self.record_focus(FocusTarget::PatchMirror, &field);
        });
        let pin = theme::text_field(
            ui,
            &self.art,
            &mut self.servers[self.selected].patch.manifest_sha256,
            "Trusted manifest SHA-256 (64 hex digits, from realm operator)",
            Vec2::new(ui.available_width(), field_height),
            64,
        );
        self.record_focus(FocusTarget::PatchPin, &pin);
        if self.patch_active() || !self.servers[self.selected].patch.manifest_url.is_empty() {
            self.patch_progress_ui(ui);
            let verify = theme::button(
                ui,
                &self.art,
                "Verify and repair",
                Vec2::new(185.0, 40.0),
                !self.patch_active()
                    && !self.needs_client()
                    && self.pending.is_none()
                    && self.child.is_none()
                    && self.screenshot.is_none(),
                theme::ButtonSkin::Standard,
            );
            self.record_focus(FocusTarget::VerifyPatch, &verify);
            if verify.clicked() {
                self.start_patch();
            }
        }
    }


}

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let elapsed = self.started.elapsed();
        let growing = self.test_vine_growth.is_none() && elapsed < Duration::from_millis(1500);
        let capture_waiting = self.screenshot.is_some() && !self.screenshot_requested;
        if self.controller_on
            || self.pending.is_some()
            || self.pending_local.is_some()
            || self.patch_job.is_some()
            || self.server_job.is_some()
            || self.client_job.is_some()
            || growing
            || capture_waiting
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if self.child.is_some() || self.announce_rx.is_some() || self.update_installing() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // Redesign 2026-10-30: the whole UI scales with the window around the default 940x790
        // (handhelds shrink to 0.8, a maximised widescreen grows to 1.5). v0.3.2: the size comes from
        // this frame's viewport rect and pixels per point (both set at frame start; `inner_rect` can lag a
        // zoom change by a frame, which made the zoom flip back and forth), and the zoom is only worked
        // out again when that physical size changes, so a zoom change can never re-trigger itself.
        let size = ctx.input(|i| {
            let native = i.viewport().native_pixels_per_point.unwrap_or(1.0);
            (i.viewport_rect().size() * i.pixels_per_point() / native).round()
        });
        if size != self.fit_size && size.x > 0.0 && size.y > 0.0 {
            self.fit_size = size;
            let zoom = (size.x / 940.0).min(size.y / 790.0).clamp(0.8, 1.5);
            if (ctx.zoom_factor() - zoom).abs() > 0.02 {
                ctx.set_zoom_factor(zoom);
            }
        }
        let native = ctx.input(|i| i.viewport().native_pixels_per_point.unwrap_or(1.0));
        let screen = ctx.input(|i| {
            Some(i.viewport().monitor_size? * i.pixels_per_point() / native)
        });
        self.room = platform::window_room().or(screen.map(|size| {
            let room = LaunchSettings::room(size.x, size.y);
            // Wine's windows on Linux count the screen's real pixels, also on a scaled desktop.
            let scale = if cfg!(target_os = "linux") { native } else { 1.0 };
            (room.0 * scale, room.1 * scale)
        }));
        if self.fit_window
            && let (Some(room), Some(screen)) = (self.room, screen)
        {
            self.fit_window = false;
            self.settings = if self.first_size {
                LaunchSettings::first(room, (screen.x * native, screen.y * native))
            } else {
                LaunchSettings::LARGEST.within(room.0, room.1)
            };
        }
        if self.font_client != self.client {
            self.font_client.clone_from(&self.client);
            let font = theme::game_font(Path::new(self.client.trim()));
            if font.is_some() != self.game_font {
                self.game_font = font.is_some();
                theme::set_fonts(ctx, font);
            }
        }
        if let Some(ip) = take_reply(&mut self.ip_rx) {
            match ip {
                Some(ip) => self.host_public = ip.to_string(),
                None => self.message = "Could not look up your public IP; type it in.".into(),
            }
        }
        self.save_prefs();
        self.retry_count(ctx);
        if let Some(rx) = &self.announce_rx {
            match rx.try_recv() {
                Ok(text) => self.message = text,
                Err(mpsc::TryRecvError::Disconnected) => self.announce_rx = None,
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if let Some(result) = take_reply(&mut self.browser_rx) {
            // With both lists out of reach, the rows from before are still worth showing.
            if result.problems.len() < 2 {
                self.book.learn(&result.servers);
                self.browser = result.servers;
            }
            self.browser_problems = result.problems;
        }
        if let Some(items) = take_reply(&mut self.news_rx) {
            if self.notes_preview {
                self.news_open = items.first().cloned();
            }
            self.news = items;
        }
        if let Some(result) = take_reply(&mut self.launcher_update_rx) {
            match result {
                Ok(found) => {
                    let new = found.filter(|(tag, _)| self.update_later.as_ref() != Some(tag));
                    self.launcher_update = new.map(|(tag, notes)| LauncherOffer { tag, notes, state: UpdateState::Offered });
                }
                Err(error) => {
                    log::warn!("Could not check for launcher updates: {error}");
                    if error.ends_with(release::NOT_FOR_THIS_COMPUTER) {
                        self.message = error;
                    }
                }
            }
        }
        self.look_again(ctx);
        self.poll_launcher_update(ctx);
        self.navigation(ctx);
        self.poll_patch();
        self.poll_server();
        self.poll_client();
        self.poll_wine();
        self.poll_characters();
        self.poll_moving(ctx);
        self.poll_mods(ctx);
        self.poll_report(ctx);
        if let Some(receiver) = &self.pending_local {
            match receiver.try_recv() {
                Ok(result) => {
                    self.pending_local = None;
                    self.read_approved(); // the start may have finished a move
                    match result {
                        Ok((child, responder, realm)) => {
                            self.child = Some((child, responder));
                            self.local = Some(realm);
                            self.count_start();
                            self.start_announcer();
                            self.message =
                                "Playing on this computer. Your own world stops when you close the game."
                                    .into();
                            self.tell_size_trouble();
                        }
                        Err(error) if self.runner.takes(&error, &self.starting) => self.message = "The game was not started.".into(),
                        Err(error) => self.message = osfr_launcher::explained(error),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_local = None;
                    self.message =
                        "Your own world stopped while it started. Restart the launcher to try again."
                            .into();
                }
                Err(mpsc::TryRecvError::Empty) if !self.start_is_stopping() && self.lock_wait.load(Ordering::Relaxed) > 0 => {
                    let seconds = self.lock_wait.load(Ordering::Relaxed);
                    self.message = format!("The last game was cut off while it saved. Your world starts by itself in {seconds} s.");
                    self.lock_told = true;
                }
                Err(mpsc::TryRecvError::Empty) if self.lock_told && !self.start_is_stopping() => {
                    self.lock_told = false;
                    self.message = starting("Starting your own world...");
                }
                Err(mpsc::TryRecvError::Empty) if !self.slow_told && self.start_is_slow() => {
                    self.slow_told = true;
                    self.message = "Your world is still loading. The first start can take a minute.".into();
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    match result {
                        Ok(child) => {
                            self.child = Some(child);
                            self.note_played();
                            self.count_start();
                            self.message = match self.packs.hint() {
                                Some(hint) => format!("The game is starting. Keep the launcher open while you play. {hint}"),
                                None => "The game is starting. Keep the launcher open while you play.".into(),
                            };
                            self.tell_size_trouble();
                        }
                        Err(error) if error.starts_with(UNPROTECTED) => {
                            let realm = self.starting.clone();
                            self.message = "The game was not started.".into();
                            self.unprotected = Some((realm, error));
                        }
                        Err(error) if self.runner.takes(&error, &self.starting) => self.message = "The game was not started.".into(),
                        Err(error) => self.message = error,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.message =
                        "The game could not be prepared. Restart the launcher to try again.".into();
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if self.stopping.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
            self.stopping = None;
        }
        if let Some((child, _)) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(ending)) => {
                    self.problem.last_exit = child.exit_code();
                    self.stop_announcer();
                    self.child = None;
                    self.staff = admin::Panel::default();
                    self.stop_local(ctx);
                    self.message = match ending {
                        Ending::Closed => "The game has closed.",
                        Ending::NeverStarted => {
                            "Free Realms closed while starting. Please press Play again."
                        }
                    }
                    .into();
                }
                // Keep the client and its responder: it may still be running.
                Err(_) => self.message = "The launcher cannot tell whether the game still runs.".into(),
                Ok(None) => (),
            }
        }
        self.focus_targets.clear();
        if self.child.is_none() && !self.admin_page && !self.settings_page && !self.servers_page && !self.host_page && !self.modding.page && !self.problem.page {
            self.art.advance_flight(ctx);
        }
        self.art.draw_backdrop(
            &ctx.layer_painter(egui::LayerId::background()),
            ctx.content_rect(),
        );
        self.redesigned_ui(ctx);
        if let Some(path) = &self.screenshot {
            let capture_delay = if self.test_vine_growth.is_some() {
                600
            } else if self.notes_preview {
                4000
            } else {
                1700
            };
            if !self.screenshot_requested
                && self.started.elapsed() > Duration::from_millis(capture_delay)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                self.screenshot_requested = true;
            }
            let screenshot = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let egui::Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(screenshot) = screenshot {
                match save_capture(path, &screenshot) {
                    Ok(()) => {
                        self.capture_ok.set(true);
                        log::info!(
                            "Screenshot saved: {}x{}",
                            screenshot.width(),
                            screenshot.height()
                        );
                    }
                    Err(error) => {
                        log::error!("Launcher screenshot failed: {error}");
                        eprintln!("Launcher screenshot failed: {error}");
                    }
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.started.elapsed() > Duration::from_secs(15) {
                log::error!("Launcher screenshot timed out");
                eprintln!("Launcher screenshot timed out.");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        self.counting.save_off();
        self.moving.end();
        // On Windows the servers end with this process, so they get their time to save here.
        self.start_watch.close();
        if let Some(stopping) = self.stopping.take() {
            let _ = stopping.join();
        }
        if let Some(job) = &self.patch_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.client_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.server_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    platform::keep_files_private();
    let raw_args: Vec<_> = std::env::args_os().skip(1).collect();
    if raw_args == ["--version"] {
        println!("{}", env!("CARGO_PKG_VERSION")); // the packages ask which of two launchers is newer
        return Ok(());
    }
    if let Some(result) =
        osfr_launcher::key_command(raw_args.iter().map(|arg| arg.to_str().unwrap_or("")))
    {
        match result {
            Ok(output) => {
                println!("{output}");
                return Ok(());
            }
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
    }
    diagnostics::init()?;
    let mut screenshot = None;
    let mut settings_page = false;
    let mut host_page = false;
    let mut admin_page = false;
    let mut reports_open = false;
    let mut client = None;
    let mut focus_play = false;
    let mut test_vine_growth = None;
    let mut download_preview = false;
    let mut patch_preview = false;
    let mut join_preview = false;
    let mut notes_preview = false;
    let mut guide_preview = false;
    let mut welcome_preview = false;
    let mut join_window_preview = false;
    let mut servers_preview = false;
    let mut cheats_preview = None;
    let mut caution_preview = None;
    let mut mods_preview = None;
    let mut report_preview = None;
    let mut listed_preview = false;
    let mut wine_preview = false;
    let mut window_size = [940.0, 790.0];
    let mut args = raw_args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
            if screenshot.is_none() {
                return Err("--screenshot requires a PNG output path.".into());
            }
        } else if arg == "--settings-page" {
            settings_page = true;
        } else if arg == "--admin-page" {
            admin_page = true;
        } else if arg == "--host-page" {
            host_page = true;
        } else if arg == "--client" {
            client = Some(args.next().ok_or("--client requires the client folder.")?);
        } else if arg == "--test-focus-play" {
            focus_play = true;
        } else if arg == "--test-vine-growth-ms" {
            let millis = args
                .next()
                .and_then(|s| s.into_string().ok())
                .ok_or("--test-vine-growth-ms requires a value from 0 to 1500.")?
                .parse::<u64>()?;
            if millis > 1500 {
                return Err("--test-vine-growth-ms requires a value from 0 to 1500.".into());
            }
            test_vine_growth = Some(millis as f32 / 1500.0);
        } else if arg == "--test-download" {
            download_preview = true;
        } else if arg == "--test-patch-progress" {
            patch_preview = true;
        } else if arg == "--test-servers" {
            servers_preview = true;
        } else if arg == "--test-cheats" {
            admin_page = true;
            cheats_preview = Some(
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .ok_or("--test-cheats requires quick, items, travel, events, type or away.")?,
            );
        } else if arg == "--test-stranger" {
            servers_preview = true;
            caution_preview = Some(strangers::Caution::Stranger {
                broker: "203.0.113.7:20043".into(),
                next: strangers::Next::Join,
            });
        } else if arg == "--test-changed" {
            servers_preview = true;
            caution_preview = Some(strangers::Caution::Changed {
                broker: "203.0.113.7:20043".into(),
                old: "3fa9".repeat(16),
                new: "71c4".repeat(16),
            });
        } else if arg == "--test-mods" {
            mods_preview = Some(false);
        } else if arg == "--test-mod-offer" {
            mods_preview = Some(true);
        } else if arg == "--test-player-reports" {
            host_page = true;
            reports_open = true;
        } else if arg == "--test-report" {
            report_preview = Some(false);
        } else if arg == "--test-report-text" {
            report_preview = Some(true);
        } else if arg == "--test-list-realm" {
            host_page = true;
            caution_preview = Some(strangers::Caution::ListRealm);
        } else if arg == "--test-listed" {
            host_page = true;
            listed_preview = true;
        } else if arg == "--test-wine" {
            wine_preview = true;
        } else if arg == "--test-join" {
            join_window_preview = true;
        } else if arg == "--test-guide" {
            guide_preview = true;
        } else if arg == "--test-welcome" {
            welcome_preview = true;
        } else if arg == "--test-notes" {
            notes_preview = true;
        } else if arg == "--test-join-flow" {
            join_preview = true;
        } else if arg == "--window-size" {
            let size = args
                .next()
                .and_then(|s| s.into_string().ok())
                .ok_or("--window-size requires WIDTHxHEIGHT in logical points.")?;
            let (width, height) = size
                .split_once('x')
                .ok_or("--window-size requires WIDTHxHEIGHT in logical points.")?;
            let settings = LaunchSettings {
                width: width.parse()?,
                height: height.parse()?,
                fill: false,
            };
            settings.validate()?;
            window_size = [settings.width as f32, settings.height as f32];
        } else {
            return Err(
                "Usage: osfr-launcher [--settings-page | --host-page | --admin-page] [--client FOLDER] [--window-size WIDTHxHEIGHT] [--screenshot existing-folder/output.png]"
                    .into(),
            );
        }
    }
    if download_preview && screenshot.is_none() {
        return Err("--test-download requires --screenshot; it performs no downloads.".into());
    }
    if cheats_preview.is_some() && screenshot.is_none() {
        return Err("--test-cheats requires --screenshot; it contacts no realm.".into());
    }
    if patch_preview && screenshot.is_none() {
        return Err(
            "--test-patch-progress requires --screenshot; it performs no downloads.".into(),
        );
    }
    if wine_preview && screenshot.is_none() {
        return Err("--test-wine requires --screenshot; it downloads and starts nothing.".into());
    }
    if join_preview && screenshot.is_none() {
        return Err("--test-join-flow requires --screenshot; it creates no profile or key.".into());
    }
    if let Some(path) = &screenshot {
        if path.extension().is_none_or(|ext| ext != "png")
            || !path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .is_dir()
            || path.exists()
        {
            return Err("Screenshot needs an unused PNG path in an existing output folder.".into());
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(window_size)
            .with_min_inner_size([640.0, 480.0])
            // A screenshot run must not take the keyboard from whoever is at the PC.
            .with_active(screenshot.is_none())
            .with_title("Free Realms Revival")
            .with_app_id("free-realms-revival"), // the name of the Linux menu entry
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let capture_requested = screenshot.is_some();
    let capture_ok = Rc::new(Cell::new(false));
    let captured = capture_ok.clone();
    let result = eframe::run_native(
        "Free Realms Revival",
        options,
        Box::new(move |cc| {
            let mut launcher = Launcher::new(
                cc,
                screenshot,
                settings_page,
                captured,
                focus_play,
                test_vine_growth,
            )
            .map_err(std::io::Error::other)?;
            launcher.launcher_dir = launcher_folder(launcher.screenshot.is_none());
            if launcher.screenshot.is_none() {
                launcher.profiles = saved_profiles();
            }
            launcher.start_release_checks(&cc.egui_ctx);
            launcher.find_characters();
            launcher.load_prefs();
            launcher.welcome_open = welcome_preview;
            launcher.patch_preview = patch_preview;
            launcher.download_preview = download_preview;
            launcher.host_page = host_page;
            launcher.admin_page = admin_page;
            launcher.hosted_reports.open = reports_open;
            if let Some(section) = &cheats_preview {
                launcher.staff = admin::Panel::preview(section);
            }
            launcher.notes_preview = notes_preview;
            if servers_preview {
                launcher.servers_page = true;
                launcher.browser = [
                    ("Housing Party", "Come decorate with us", "some-host", Some(true)),
                    ("Kart Night", "Demo Derby every evening", "", Some(true)),
                    ("Sanctuary Hangout", "", "a-github-name-of-thirty-nine-characters", None),
                    ("A name of thirty-two characters!", "This description uses all of the one hundred characters that the list allows a host to write in here.", "another-host", Some(false)),
                ]
                .iter()
                .enumerate()
                .map(|(i, (name, about, owner, online))| osfr_launcher::directory::Listing {
                    name: (*name).into(),
                    description: (*about).into(),
                    address: format!("203.0.113.{}:20042", i + 7),
                    broker: format!("203.0.113.{}:20043", i + 7),
                    identity: format!("{:02x}", i).repeat(32),
                    owner: (*owner).into(),
                    region: if owner.is_empty() { "" } else { "EU" }.into(),
                    online: *online,
                    stale: *online == Some(false),
                    rules: osfr_launcher::rules::Rules::read(&[
                        serde_json::json!({"cheats": false, "cheats_used": false, "starting_coins": 0, "coin_rate": 100, "xp_rate": 100}),
                        serde_json::json!({"cheats": true, "cheats_used": true, "starting_coins": 5000, "coin_rate": 200, "xp_rate": 150}),
                        serde_json::json!(null),
                        serde_json::json!({"cheats": false, "cheats_used": true, "starting_coins": 1_000_000, "starting_station_cash": 1_000_000, "coin_rate": 999, "xp_rate": 999}),
                    ][i]),
                    ..Default::default()
                })
                .collect();
                launcher.browser_problems = vec!["The live list cannot be reached right now.".into()];
                launcher.book.toggle(&launcher.browser[1].clone());
                for (n, name, days) in [(1, "", 0), (9, "Robin's realm", 1), (0, "", 12)] {
                    let broker = format!("203.0.113.{}:20043", n + 7);
                    if let Ok(profile) = auth::Profile::new(&format!("realm-{n}"), "Realm", &broker, [n; 32], "Rowan") {
                        let at = book::now() - days * 86_400;
                        launcher.book.played(&profile, &format!("203.0.113.{}:20042", n + 7), name, at);
                    }
                }
                launcher.book.learn(&launcher.browser);
            }
            launcher.strangers.caution = caution_preview;
            if wine_preview {
                launcher.runner = runner::Runner::preview();
            }
            if let Some(offer) = mods_preview {
                launcher.preview_mods(offer);
            }
            if let Some(read) = report_preview {
                launcher.preview_report(read);
            }
            if listed_preview {
                launcher.host = true;
                launcher.host_internet = true;
                launcher.host_public = "203.0.113.7".into();
                launcher.list_realm = true;
                launcher.list_warned = true;
            }
            if join_window_preview {
                launcher.join_open = true;
                launcher.join_address = "203.0.113.7:20042".into();
                launcher.join_identity = "3fa9".repeat(16);
                launcher.join_handle = "Rowan".into();
            }
            if guide_preview {
                launcher.news_open = Some(redesign::guide_item());
            }
            if let Some(folder) = &client {
                launcher.client = folder.to_string_lossy().into_owned();
            }
            launcher.check_server_on_start();
            if join_preview {
                launcher.load_join_preview();
            }
            if patch_preview {
                if let Ok(mut progress) = launcher.patch_progress.lock() {
                    *progress = Progress {
                        files_done: 12,
                        files_total: 22,
                        bytes_done: 5242880,
                        bytes_total: 12582912,
                        current_file: "data/client.pack".into(),
                        phase: "Downloading",
                    };
                }
                launcher.message =
                    "Updating game files. You can play once they are checked.".into();
            }
            Ok(Box::new(launcher))
        }),
    );
    if let Err(error) = &result {
        log::error!("run_native failed: {error}");
    } else {
        log::info!("run_native returned successfully");
    }
    result?;
    if capture_requested && !capture_ok.get() {
        return Err("Launcher closed without saving its screenshot.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First use: Play locally without `server/` downloads it and starts nothing. Here GitHub is
    /// a closed loopback port, so the download fails and the message says so.
    #[test]
    fn play_locally_without_the_server_downloads_it_and_never_launches() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(
            &cc,
            None,
            false,
            Rc::new(Cell::new(false)),
            false,
            Some(1.0),
        )
        .unwrap();
        app.screenshot = None;
        let dir = std::env::temp_dir().join(format!("osfr-first-use-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        app.launcher_dir = Some(dir.clone());
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        app.release = ReleaseSource {
            api_url: format!("http://{closed}/latest"),
            download_base: format!("http://{closed}/download"),
            ..Default::default()
        };
        app.play_locally();
        assert!(
            app.server_job.is_some(),
            "the first click starts the download"
        );
        app.play_locally();
        assert!(
            app.message.contains("Try again in a moment"),
            "a second click waits: {}",
            app.message
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.server_job.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            app.poll_server();
        }
        assert!(app.server_job.is_none());
        assert!(
            app.message.contains("Could not download your own world"),
            "{}",
            app.message
        );
        assert!(app.pending_local.is_none() && app.local.is_none() && app.child.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A79: the PLAY press that started the server download goes on to start the realm once the
    /// install lands. Here it stops at the empty client folder, which shows `play_locally` ran.
    /// A failed download, or a job PLAY did not start, starts nothing.
    #[test]
    fn a_first_play_starts_the_realm_once_the_server_installs() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(
            &cc,
            None,
            false,
            Rc::new(Cell::new(false)),
            false,
            Some(1.0),
        )
        .unwrap();
        app.screenshot = None;
        app.client = String::new();
        app.host = false;
        let dir = std::env::temp_dir().join(format!("osfr-first-play-{}", std::process::id()));
        let bin = dir.join("server").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(dir.join("server").join("content")).unwrap();
        for name in ["osfr-gateway", "osfr-login", "osfr-account"].map(platform::program) {
            std::fs::write(bin.join(name), b"").unwrap();
        }
        app.launcher_dir = Some(dir.clone());
        let outcome = || release::Outcome {
            tag: "v2".into(),
            installed: true,
            files_downloaded: 1,
            bytes_downloaded: 1,
        };
        let finish = |app: &mut Launcher, result: Result<release::Outcome, String>, play: bool| {
            let (sender, receiver) = mpsc::channel();
            sender.send(result).unwrap();
            app.server_job = Some(ServerJob {
                cancel: Arc::new(AtomicBool::new(false)),
                result: receiver,
                progress: Arc::new(Mutex::new(Progress::default())),
                had_server: false,
                shown: String::new(),
                before: String::new(),
                pace: Default::default(),
            });
            app.play_after_server = play;
            app.poll_server();
        };
        finish(&mut app, Ok(outcome()), false);
        assert!(app.message.contains("is here (v2)"), "{}", app.message);
        finish(&mut app, Err("offline".into()), true);
        assert!(app.message.contains("Could not download"), "{}", app.message);
        assert!(!app.play_after_server);
        // PLAY on somebody else's server: the own world does not open after that game.
        app.play_after_server = true;
        let own = std::mem::replace(&mut app.servers[app.selected].address, "203.0.113.7:20042".into());
        app.play();
        app.servers[app.selected].address = own;
        assert!(!app.play_after_server);
        // The same when another server is only picked.
        let own = app.selected;
        app.play_after_server = true;
        app.pick_server(own);
        assert!(app.play_after_server, "still the same one");
        app.pick_server(own + 1);
        assert!(!app.play_after_server);
        app.pick_server(own);
        finish(&mut app, Ok(outcome()), true);
        assert_eq!(app.message, "Press DOWNLOAD CLIENT on the Play tab first.");
        assert!(!app.play_after_server && app.server_job.is_none() && app.pending_local.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn server_job_messages_cover_install_update_offline_and_current() {
        let outcome = |installed| release::Outcome {
            tag: "v2".into(),
            installed,
            files_downloaded: 0,
            bytes_downloaded: 0,
        };
        let mut progress = Progress::default();
        let say = |had, progress: &Progress, done: Option<Result<release::Outcome, String>>| {
            server_message(had, progress, done.as_ref(), &Default::default())
        };
        progress.phase = "Update available";
        assert_eq!(
            say(true, &progress, None).unwrap(),
            "A world update is available."
        );
        progress.phase = "Downloading";
        (progress.files_done, progress.files_total) = (1, 4);
        (progress.bytes_done, progress.bytes_total) = (1 << 20, 4 << 20);
        assert_eq!(
            say(true, &progress, None).unwrap(),
            "World update: 25%"
        );
        assert_eq!(say(false, &progress, None).unwrap(), "Your world: 25%");
        assert_eq!(say(true, &progress, Some(Ok(outcome(false)))), None);
        assert!(
            say(true, &progress, Some(Ok(outcome(true))))
                .unwrap()
                .contains("updated to v2")
        );
        assert!(
            say(false, &progress, Some(Ok(outcome(true))))
                .unwrap()
                .contains("is here (v2)")
        );
        let offline = say(
            true,
            &progress,
            Some(Err("Patch connection failed.".into())),
        )
        .unwrap();
        assert!(offline.contains("You can play what is installed"), "{offline}");
        let first = say(
            false,
            &progress,
            Some(Err("Patch connection failed.".into())),
        )
        .unwrap();
        assert!(
            first.starts_with("Could not download your own world"),
            "{first}"
        );
    }

    #[test]
    fn patch_ui_routes_repair_and_gates_play_for_the_verified_selection() {
        use std::io::{BufRead, BufReader, Write};
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(
            &cc,
            None,
            false,
            Rc::new(Cell::new(false)),
            false,
            Some(1.0),
        )
        .unwrap();
        let folder = std::env::temp_dir()
            .join("osfr-launcher-test-work")
            .join(format!("ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = b"verified fixture";
        let manifest = serde_json::to_vec(&serde_json::json!({"version":1,"files":[{
            "path":"a.bin","size":file.len(),"sha256":patch::sha256(file).unwrap()
        }]}))
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let managed = folder.join("client");
        std::fs::create_dir_all(&managed).unwrap();
        std::fs::write(managed.join("FreeRealms.exe"), b"").unwrap();
        std::fs::write(folder.join("FreeRealms.exe"), b"").unwrap();
        app.launcher_dir = Some(folder.clone());
        app.download_pending = true;
        app.client = managed.to_string_lossy().into_owned();
        app.servers[0].patch = PatchSource {
            manifest_url: format!("http://{}/manifest.json", listener.local_addr().unwrap()),
            manifest_sha256: patch::sha256(&manifest).unwrap(),
            mirror_url: None,
        };
        app.poll_patch();
        assert!(app.patch_job.is_none(), "do not patch a partial managed install");
        app.client = folder.to_string_lossy().into_owned();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut count = 0;
            while count < 2 && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        // An accepted socket inherits the listener's non-blocking mode on Windows.
                        socket.set_nonblocking(false).unwrap();
                        socket
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut reader = BufReader::new(socket.try_clone().unwrap());
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                        }
                        let body = if count == 0 {
                            manifest.as_slice()
                        } else {
                            file
                        };
                        write!(
                            socket,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .unwrap();
                        socket.write_all(body).unwrap();
                        count += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("{e}"),
                }
            }
            assert_eq!(count, 2);
        });
        assert!(!app.patch_allows_play());
        app.play();
        assert!(
            app.pending.is_none(),
            "PLAY must not reach client preparation before patch verification"
        );
        app.poll_patch(); // Automatic main-screen route, also used by update().
        assert!(app.patch_job.is_some());
        assert!(!app.patch_allows_play());
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.patch_job.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            app.poll_patch();
        }
        server.join().unwrap();
        assert!(app.patch_allows_play(), "{}", app.message);
        assert_eq!(std::fs::read(folder.join("a.bin")).unwrap(), file);
        assert_eq!(app.patch_progress.lock().unwrap().phase, "Ready");
        app.client.push_str("-other");
        assert!(
            !app.patch_allows_play(),
            "verification must belong to this client folder"
        );
        app.client = folder.to_string_lossy().into_owned();
        app.servers[0].patch.manifest_sha256 = "00".repeat(32);
        assert!(
            !app.patch_allows_play(),
            "changed pin must invalidate readiness"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_realm_joined_on_this_pc_is_not_the_launchers_own() {
        let at = |address: &str, profile_id: &str| Server {
            name: "Realm".into(),
            address: address.into(),
            profile_id: profile_id.into(),
            patch: PatchSource::default(),
        };
        assert!(at("127.0.0.1:20042", "").is_local() && at("127.0.0.1:20042", LOCAL_PROFILE).is_local());
        assert!(!at("127.0.0.1:20042", "realm-1").is_local() && !at("192.0.2.1:20042", "").is_local());
    }

    #[test]
    fn play_profile_login_calls_authenticator_and_maps_each_error_message() {
        let profile = auth::Profile::new(
            "fixture",
            "Fixture realm",
            "127.0.0.1:20043",
            [42; 32],
            "acct_001",
        )
        .unwrap();
        let cases = [
            (
                AuthError::ServerUnreachable,
                "This server does not answer. It may be offline. Try again later, or ask the person who runs it.",
            ),
            (
                AuthError::WrongServerIdentity,
                "Stopped: this server shows a different identity than the one you joined. Someone else may be pretending to be it. Ask the person who runs it, outside the game, before you join it again.",
            ),
            (
                AuthError::Refused,
                "The server refused the login. Another player may have that name, or the host only lets in people on a list. Join again with another name, or ask the host to add yours.",
            ),
            (
                AuthError::TryLater,
                "Server closed the login request. Try again later.",
            ),
            (
                AuthError::Timeout,
                "The server took too long to answer. Try again in a moment.",
            ),
            (
                AuthError::InvalidReply,
                "The server sent an answer that the launcher does not understand. One of the two may need an update.",
            ),
            (
                AuthError::InvalidProfile,
                "The saved details of this server cannot be read. Join it again with the details from its host.",
            ),
            (
                AuthError::KeyStorage,
                "Cannot access the private profile files. Check their permissions.",
            ),
            (
                AuthError::RandomUnavailable,
                "This computer could not make a secure key. Restart it, then try again.",
            ),
        ];
        for (error, message) in cases {
            let mut called = false;
            let mut loaded = false;
            let login = RealmLogin {
                profile_id: "fixture".into(),
                broker: None,
            };
            let result = login.session_with(
                "127.0.0.1:20042",
                |id| {
                    loaded = true;
                    assert_eq!(id, "fixture");
                    Ok(profile.clone())
                },
                |selected| {
                    called = true;
                    assert_eq!(selected, &profile);
                    Err(error)
                },
            );
            assert!(loaded, "PLAY must load the selected realm's profile");
            assert!(called, "PLAY must call the selected profile's login");
            match result {
                Err(error) => assert_eq!(error, message),
                Ok(_) => panic!("PLAY unexpectedly accepted an authentication error"),
            }
        }
    }

    #[test]
    fn controller_focus_wraps_around_the_visible_settings() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), true,
            Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        for expanded in [false, true] {
            app.advanced_open = expanded;
            app.focus_targets.clear();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.settings_ui(ui));
            });
            let first = app.focus_targets.first().unwrap().1;
            let last = app.focus_targets.last().unwrap().1;
            ctx.memory_mut(|mem| mem.request_focus(first));
            app.move_controller_focus(&ctx, false);
            assert!(ctx.memory(|mem| mem.has_focus(last)));
            for (_, id) in &app.focus_targets {
                app.move_controller_focus(&ctx, true);
                assert!(ctx.memory(|mem| mem.has_focus(*id)));
            }
        }
    }

    #[test]
    fn patch_cancel_is_rendered_only_while_patch_is_active() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(
            &cc,
            None,
            false,
            Rc::new(Cell::new(false)),
            false,
            Some(1.0),
        )
        .unwrap();
        let frame = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(900.0, 120.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(frame.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.patch_progress_ui(ui));
        });
        assert!(
            !app.focus_targets
                .iter()
                .any(|(target, _)| *target == FocusTarget::CancelPatch)
        );

        app.focus_targets.clear();
        app.patch_preview = true;
        let _ = ctx.run(frame, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.patch_progress_ui(ui));
        });
        assert!(
            app.focus_targets
                .iter()
                .any(|(target, _)| *target == FocusTarget::CancelPatch)
        );
    }

    #[test]
    fn bundled_banner_fits_startup_texture_limit() {
        // CreationContext still has egui's default limit before its first frame.
        let ctx = egui::Context::default();
        let banner = load_banner(&ctx).unwrap();
        let limit = ctx.input(|input| input.max_texture_side);
        let [width, height] = banner.size();
        assert!(width > 0 && height > 0 && width <= limit && height <= limit);
        // Redesign 2026-10-30: the wordmark (869x300) replaces the 3:1 banner.
        assert!((width as f32 / height as f32 - 869.0 / 300.0).abs() < 0.01);
    }

    #[test]
    fn capture_refuses_existing_files() {
        let path = std::env::temp_dir().join(format!("osfr-capture-{}.png", std::process::id()));
        let _owned = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let image = egui::ColorImage::filled([2, 2], Color32::GREEN);
        assert!(save_capture(&path, &image).is_err());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        drop(_owned);
        std::fs::remove_file(path).unwrap();
    }
}

/// The folder holds the game (a moved or half-downloaded folder does not).
pub(crate) fn client_folder_ok(client: &str) -> bool {
    !client.trim().is_empty() && Path::new(client.trim()).join("FreeRealms.exe").is_file()
}

/// Server browser: the realm's listing key file (32 random bytes, made once beside the local realm).
fn listing_key_path() -> Option<PathBuf> {
    let path = auth::ensure_profile_directory(LOCAL_PROFILE)
        .ok()?
        .join("realm")
        .join("listing.key");
    osfr_launcher::local::server_identity(&path).ok()?;
    Some(path)
}
