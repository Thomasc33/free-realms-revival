//! Runs the game with less than the player's own rights, because a realm run by a stranger may
//! take over the 2014 client (its packet readers, Lua UI and embedded browser are all closed code).
//!
//! What a taken-over game still cannot do:
//! - **Read the player's files.** Its token is *restricted*: Windows allows an access only when the
//!   player's account AND one of a short list of SIDs are both allowed. Documents, browser
//!   profiles and this launcher's keys grant the account only. The client folder grants
//!   [`GAME_SID`], a SID that exists for this alone.
//! - **Write outside its own corner.** It runs at low integrity, so it can change only what carries
//!   a low label: `Logs`, its photos, a handful of settings files, and a private folder emptied every launch.
//!   The faces it draws and the two packs the card table opens for writing start afresh each time
//!   too. It cannot change the game's own program files, so nothing it does survives there.
//! - **Touch other programs.** Low integrity and the job object keep it from opening, hooking or
//!   messaging them, from reading the clipboard, and from outliving the launcher.
//!
//! What this does not stop: network connections (to the internet, the home network and this PC),
//! pictures of the screen, reading files every account on the PC may read, and flaws in Windows or
//! its drivers. SECURITY.md says so to players.
use crate::{Result, no_link};
use std::{
    ffi::OsStr,
    fs, io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, HLOCAL, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACL, Authorization::*, CONTAINER_INHERIT_ACE, CreateRestrictedToken,
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorSacl,
        GetTokenInformation, INHERIT_ONLY_ACE, LABEL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR,
        PSID, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_GROUPS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        TOKEN_USER, TokenDefaultDacl, TokenIntegrityLevel, TokenLogonSid, TokenUser,
    },
    Storage::FileSystem::{DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, WRITE_OWNER},
    System::{JobObjects::*, Threading::*},
};

/// Stands for "the sandboxed game" in the client folder's permissions. Made up for this launcher:
/// no account has it, so an entry naming it lets nobody else in. Explorer shows it as an unknown
/// account.
pub const GAME_SID: &str = "S-1-5-21-1179210316-1380272451-1163284301-1000";
/// The game, its web view helper, and a little room; it needs no other program.
const MAX_PROCESSES: u32 = 6;
/// Files in the client folder the game rewrites, with what a missing one starts as. Everything else
/// there is read-only to it.
const WRITABLE: [(&str, &str); 5] = [
    ("UserOptions.ini", crate::DEFAULT_OPTIONS),
    ("SaveSettings", "SavedSettings = {\r\n}\r\n"),
    ("SavedClientTimers.txt", ""),
    ("ActivityUserData.ini", ""),
    ("ThemeParseLog.txt", ""),
];

/// Its logs and the photos the camera button takes. These are kept. The video button saves in
/// the player's own Videos folder, which stays closed: it reports an error.
const WRITABLE_FOLDERS: [&str; 2] = ["Logs", "ImageCaptureOutput"];

/// Where the game keeps the pictures it takes of characters' faces; it makes them again itself.
const PORTRAITS: &str = "Resources/images/heads";
/// The game copies the card games' file list into this pack before it opens a card table. Refused,
/// it tries the next number for ever: the table stays at "Loading..." and the log fills the disk.
const CARD_PACK: &str = "tcg/AssetsTcgW_000.pack";
/// The card games write here on the way out, and close the whole game if they may not. The server
/// keeps the player's decks, so these copies need not last.
const CARD_DECKS: &str = "tcg/data/decks";
const CARD_TOURNAMENT_DECKS: &str = "tcg/data/decks/tournament";
/// The card games' own settings, such as which tips to stop showing. Kept, like `UserOptions.ini`.
const CARD_SETTINGS: &str = "tcg/frtcg.ini";

/// `PROCESS_CREATION_MITIGATION_POLICY_*_ALWAYS_ON` (winbase.h).
const MITIGATIONS: u64 = 0x1 // DEP
    | 0x2 // ... with ATL thunk emulation, which code of the client's age needs
    | 0x4 // SEHOP
    | 1 << 8 // move images that have relocations
    | 1 << 12 // end on heap corruption
    | 1 << 16 // bottom-up ASLR
    | 1 << 32 // no legacy extension DLLs
    | 1 << 52 // no DLL from a network path
    | 1 << 56; // no DLL from a low-integrity file, such as one the game wrote

fn os_error(step: &str) -> String {
    format!("{step}: {}", io::Error::last_os_error())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Memory Windows hands out and wants back through `LocalFree`.
struct Local(HLOCAL);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: only ever built from a pointer the callee allocated with LocalAlloc.
        unsafe { LocalFree(self.0) };
    }
}

fn sid(text: &str) -> Result<Local> {
    let mut sid: PSID = null_mut();
    // SAFETY: a NUL-terminated string in, an allocated SID out.
    if unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &mut sid) } == 0 {
        return Err(os_error("sid"));
    }
    Ok(Local(sid))
}

fn trust(sid: PSID, rights: u32, inherit: u32) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inherit,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    }
}

/// `entries` added to the entries of `old` (null: none).
fn merge(entries: &[EXPLICIT_ACCESS_W], old: *const ACL) -> Result<Local> {
    let mut merged: *mut ACL = null_mut();
    // SAFETY: the callers keep every SID and `old` alive for the call.
    match unsafe { SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), old, &mut merged) } {
        0 => Ok(Local(merged.cast())),
        error => Err(format!("build permissions: error {error}")),
    }
}

/// The player's own account, as SID text.
fn account() -> Result<String> {
    // SAFETY: every pointer names a live local; the token handle and the text are owned at once.
    unsafe {
        let mut own = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own) == 0 {
            return Err(os_error("open token"));
        }
        let own = OwnedHandle::from_raw_handle(own);
        let (mut value, mut size) = ([0_u64; 32], 0);
        let room = size_of_val(&value) as u32;
        let handle = own.as_raw_handle();
        if GetTokenInformation(handle, TokenUser, value.as_mut_ptr().cast(), room, &mut size) == 0 {
            return Err(os_error("read token"));
        }
        let user = (*value.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut text = null_mut();
        if ConvertSidToStringSidW(user, &mut text) == 0 {
            return Err(os_error("sid"));
        }
        let _text = Local(text.cast());
        let length = (0..200).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16(std::slice::from_raw_parts(text, length)).map_err(|_| "sid".into())
    }
}

/// Add an "allow" entry for the game to `path` (and what is below it), keeping every other entry,
/// and one for the player's account: Windows asks for both, and the game does not have the
/// administrator rights that may be the account's only way in (a folder on a second drive).
/// Does nothing when both are already there, so only the first launch walks the client folder.
fn allow(path: &Path, rights: u32) -> Result<()> {
    let writing = rights & FILE_GENERIC_WRITE == FILE_GENERIC_WRITE;
    // The launcher needs WRITE_OWNER to set the low label. The game cannot use it: GAME_SID lacks it.
    let own = rights | if writing { WRITE_OWNER } else { 0 };
    let needed = [(sid(GAME_SID)?, rights), (sid(&account()?)?, own)];
    let name = wide(path);
    let (mut old, mut held): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
    // SAFETY: `old` points into `held`, which `_held` frees after its last use; ACEs are read only
    // within the ACL Windows returned.
    unsafe {
        let error = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut held,
        );
        if error != 0 {
            return Err(format!("read permissions: error {error}"));
        }
        let _held = Local(held);
        if old.is_null() {
            return Err("the drive has no file permissions".into());
        }
        let mut there = [false; 2];
        for index in 0..u32::from((*old).AceCount) {
            let mut ace = null_mut();
            if GetAce(old, index, &mut ace) != 0 {
                let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                if (*ace).Header.AceType == 0 // ACCESS_ALLOWED_ACE_TYPE
                    && u32::from((*ace).Header.AceFlags) & INHERIT_ONLY_ACE == 0
                {
                    for ((sid, rights), there) in needed.iter().zip(&mut there) {
                        *there |= (*ace).Mask & rights == *rights
                            && EqualSid((&raw mut (*ace).SidStart).cast(), sid.0) != 0;
                    }
                }
            }
        }
        if there == [true; 2] {
            return Ok(());
        }
        const BELOW: u32 = CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE;
        let below = if path.is_dir() { BELOW } else { 0 };
        let mut entries = needed.each_ref().map(|(sid, rights)| trust(sid.0, *rights, below)).to_vec();
        if path.is_dir() && writing {
            // What is inside may go, the folder may not. The client empties and remakes `Logs` as it
            // starts, cannot make it in the read-only client folder, and then crashes.
            entries.extend(needed.each_ref().map(|(sid, _)| trust(sid.0, DELETE, BELOW | INHERIT_ONLY_ACE)));
        }
        let merged = merge(&entries, old)?;
        let error = SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            merged.0.cast(),
            null(),
        );
        if error != 0 {
            return Err(format!("set permissions: error {error}"));
        }
    }
    Ok(())
}

/// Let the game write `path`: its entry in the permissions, and the low label its token needs.
fn allow_writing(path: &Path) -> Result<()> {
    if no_link(path)?.is_file() && crate::hard_link(path)? {
        return Err("a client file is hard-linked".into());
    }
    allow(
        path,
        FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE,
    )?;
    let label = if path.is_dir() {
        "S:(ML;OICI;NW;;;LW)"
    } else {
        "S:(ML;;NW;;;LW)"
    };
    let mut found: PSECURITY_DESCRIPTOR = null_mut();
    let (mut present, mut acl, mut defaulted) = (0, null_mut(), 0);
    // SAFETY: `acl` points into the descriptor `_found` keeps alive to the end of the block.
    let error = unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(label).as_ptr(),
            SDDL_REVISION_1,
            &mut found,
            null_mut(),
        ) == 0
        {
            return Err(os_error("label"));
        }
        let _found = Local(found);
        if GetSecurityDescriptorSacl(found, &mut present, &mut acl, &mut defaulted) == 0 {
            return Err(os_error("label"));
        }
        SetNamedSecurityInfoW(
            wide(path).as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null(),
            acl,
        )
    };
    if error != 0 {
        return Err(format!("label a file: error {error}"));
    }
    Ok(())
}

/// The game's token: the player's, without privileges or administrator rights, restricted to the
/// SIDs below, at low integrity.
fn token() -> Result<OwnedHandle> {
    // SAFETY: every pointer names a live local; handles are owned as soon as they exist.
    unsafe {
        let mut own = null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
            &mut own,
        ) == 0
        {
            return Err(os_error("open token"));
        }
        let own = OwnedHandle::from_raw_handle(own);
        let read = |class| {
            // One SID and its header, which points at it: on the heap, so moving keeps it valid.
            let (mut value, mut size) = (vec![0_u64; 32], 0);
            let room = size_of_val(value.as_slice()) as u32;
            let handle = own.as_raw_handle();
            if GetTokenInformation(handle, class, value.as_mut_ptr().cast(), room, &mut size) == 0 {
                return Err(os_error("read token"));
            }
            Ok(value)
        };
        let (logon, user) = (read(TokenLogonSid)?, read(TokenUser)?);
        // The logon session's SID opens the desktop the window appears on.
        let logon = (*logon.as_ptr().cast::<TOKEN_GROUPS>()).Groups[0].Sid;
        let user = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;

        // Everyone and Users: Windows' own files and the graphics driver grant no narrower group.
        // Interactive: Windows' audio service lets nobody else open DirectSound, and the game is
        // silent without it (waveOut alone would do with S-1-5-12). Personal files do not grant it.
        let sids = [
            sid(GAME_SID)?,
            sid("S-1-1-0")?,
            sid("S-1-5-32-545")?,
            sid("S-1-5-4")?,
        ];
        let allowed: Vec<_> = sids
            .iter()
            .map(|sid| sid.0)
            .chain([logon])
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: 0,
            })
            .collect();
        const DISABLE_MAX_PRIVILEGE: u32 = 1;
        const LUA_TOKEN: u32 = 4;
        let mut restricted = null_mut();
        if CreateRestrictedToken(
            own.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
            0,
            null(),
            0,
            null(),
            allowed.len() as u32,
            allowed.as_ptr(),
            &mut restricted,
        ) == 0
        {
            return Err(os_error("restrict token"));
        }
        let token = OwnedHandle::from_raw_handle(restricted);
        let set = |class, value: *const std::ffi::c_void, size: usize| {
            SetTokenInformation(token.as_raw_handle(), class, value, size as u32) != 0
        };
        // What the game makes for itself (threads, events, pipes) must pass both checks too.
        let system = sid("S-1-5-18")?;
        let default = merge(
            &[sids[0].0, user, system.0].map(|sid| trust(sid, GENERIC_ALL, 0)),
            null(),
        )?;
        let default = TOKEN_DEFAULT_DACL {
            DefaultDacl: default.0.cast(),
        };
        if !set(
            TokenDefaultDacl,
            (&raw const default).cast(),
            size_of_val(&default),
        ) {
            return Err(os_error("default permissions"));
        }
        let low = sid("S-1-16-4096")?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: low.0,
                Attributes: 0x20, // SE_GROUP_INTEGRITY
            },
        };
        if !set(
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of_val(&label),
        ) {
            return Err(os_error("low integrity"));
        }
        Ok(token)
    }
}

/// The game and anything it starts end with this handle, so they never outlive the launcher.
fn job() -> Result<OwnedHandle> {
    // SAFETY: fixed-size structures of the documented classes, all alive for the calls.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(os_error("job"));
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        limits.BasicLimitInformation.ActiveProcessLimit = MAX_PROCESSES;
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        let set = |class, value: *const std::ffi::c_void, size: usize| {
            SetInformationJobObject(job.as_raw_handle(), class, value, size as u32) != 0
        };
        if !set(
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits),
        ) || !set(
            JobObjectBasicUIRestrictions,
            (&raw const ui).cast(),
            size_of_val(&ui),
        ) {
            return Err(os_error("job limits"));
        }
        Ok(job)
    }
}

/// End `child` (a local server) with this launcher, however the launcher ends. A crashed launcher
/// otherwise leaves its servers running, and the next Play stops at their log files and ports.
pub(crate) fn end_with_launcher(child: &std::process::Child) -> Result<()> {
    // Never closed by us: Windows closes it with the launcher, and that ends what is in it.
    static JOB: std::sync::OnceLock<OwnedHandle> = std::sync::OnceLock::new();
    // SAFETY: a fixed-size structure of the documented class and live handles.
    unsafe {
        if JOB.get().is_none() {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(os_error("job"));
            }
            let job = OwnedHandle::from_raw_handle(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(os_error("job limits"));
            }
            let _ = JOB.set(job);
        }
        let job = JOB.get().ok_or("job")?;
        if AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0 {
            return Err(os_error("join job"));
        }
    }
    Ok(())
}

/// Only what Windows and the graphics driver need, with every personal folder pointing at `home`.
/// The launcher's own environment can hold other programs' secrets.
fn environment(home: &Path) -> Vec<u16> {
    const KEPT: [&str; 18] = [
        "ALLUSERSPROFILE",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramW6432",
        "DriverData",
        "NUMBER_OF_PROCESSORS",
        "OS",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
        "PROCESSOR_LEVEL",
        "PROCESSOR_REVISION",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "SystemDrive",
        "SystemRoot",
        "windir",
    ];
    let mut rows: Vec<_> = KEPT
        .iter()
        .filter_map(|&key| Some((key, std::env::var_os(key)?)))
        .collect();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    rows.push(("PATH", format!(r"{windows}\System32;{windows}").into()));
    for (key, folder) in [
        ("APPDATA", "Roaming"),
        ("LOCALAPPDATA", "Local"),
        ("TEMP", "Temp"),
        ("TMP", "Temp"),
    ] {
        rows.push((key, home.join(folder).into()));
    }
    rows.push(("USERPROFILE", home.into()));
    rows.sort_by_key(|(key, _)| key.to_ascii_uppercase());
    let mut block = Vec::new();
    for (key, value) in rows {
        block.extend(OsStr::new(key).encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide().chain([0]));
    }
    block.push(0);
    block
}

/// The game's command line. The client reads it raw and does not recognise a quoted
/// `"inifile=Baseline.ini"`: it then starts from the stock ClientConfig.ini (the dead official
/// servers) and opens that file's crash page. So arguments go unquoted, and one that would need
/// quotes is refused.
fn command_line(exe: &Path, arguments: &[String]) -> Result<String> {
    if arguments
        .iter()
        .any(|a| a.is_empty() || a.contains(|c: char| c.is_whitespace() || c == '"' || c == '\0'))
    {
        return Err("a game setting contains a space or a quote".into());
    }
    Ok(format!("\"{}\" {}", exe.display(), arguments.join(" ")))
}

/// The game is older than `\\?\` paths (`canonicalize` returns them); give it the ordinary form.
fn plain(path: &Path) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC\\") => rest.into(),
        _ => path.to_owned(),
    }
}

/// The portraits, the card pack and the card decks: the game reads them back, so they start empty
/// at every launch and nothing one realm leaves in them meets the next.
fn fresh_corners(client: &Path) -> Result<()> {
    let file = |error: io::Error| format!("prepare the game's own files: {error}");
    empty_corner(&client.join(PORTRAITS))?;
    let pack = client.join(CARD_PACK);
    if pack.parent().is_some_and(Path::is_dir) {
        empty_corner(&client.join(CARD_DECKS))?;
        empty_corner(&client.join(CARD_TOURNAMENT_DECKS))?;
        let settings = client.join(CARD_SETTINGS);
        if fs::symlink_metadata(&settings).is_err() {
            fs::write(&settings, "").map_err(file)?;
        }
        if !no_link(&settings)?.is_file() {
            return Err("the card settings are a link".into());
        }
        allow_writing(&settings)?;
        if fs::symlink_metadata(&pack).is_ok() && !no_link(&pack)?.is_file() {
            return Err("the card pack is a link".into());
        }
        fs::write(&pack, "").map_err(file)?;
        allow_writing(&pack)?;
    }
    // `card_art::install` has just put the shipped one back; without a clean copy to do that from,
    // the only one there is stays read-only.
    if client.join(crate::card_art::STOCK_PACK).is_file() {
        allow_writing(&client.join(crate::card_art::PACK))?;
    }
    Ok(())
}

/// A folder the game may write in, with nothing in it. Emptied, not remade: the folder itself may
/// belong to an administrator.
fn empty_corner(folder: &Path) -> Result<()> {
    let file = |error: io::Error| format!("prepare the game's own files: {error}");
    fs::create_dir_all(folder).map_err(file)?;
    if !no_link(folder)?.is_dir() {
        return Err(format!("{} is a link", folder.display()));
    }
    for entry in fs::read_dir(folder).map_err(file)? {
        let entry = entry.map_err(file)?;
        if entry.file_type().map_err(file)?.is_dir() {
            fs::remove_dir_all(entry.path()).map_err(file)?;
        } else {
            fs::remove_file(entry.path()).map_err(file)?;
        }
    }
    allow_writing(folder)
}

/// Prepare the folders, then start `FreeRealms.exe` of `client` inside the sandbox; returns the
/// process and its job. `home` is the game's private folder: emptied here, so nothing one realm
/// leaves in it meets the next.
pub(crate) fn start(
    client: &Path,
    arguments: &[String],
    home: &Path,
) -> Result<(OwnedHandle, OwnedHandle)> {
    let file = |error: io::Error| format!("prepare the game's private folder: {error}");
    if fs::symlink_metadata(home).is_ok() {
        if !no_link(home)?.is_dir() {
            return Err("the game's private folder is a link".into());
        }
        fs::remove_dir_all(home).map_err(file)?;
    }
    for folder in ["Local", "Roaming", "Temp"] {
        fs::create_dir_all(home.join(folder)).map_err(file)?;
    }
    allow_writing(home)?;
    allow(client, FILE_GENERIC_READ | FILE_GENERIC_EXECUTE)?;
    for folder in WRITABLE_FOLDERS {
        let folder = client.join(folder);
        fs::create_dir_all(&folder).map_err(file)?;
        allow_writing(&folder)?;
    }
    for (name, start) in WRITABLE {
        let path = client.join(name);
        if fs::symlink_metadata(&path).is_err() {
            fs::write(&path, start).map_err(file)?;
        }
        allow_writing(&path)?;
    }
    fresh_corners(client)?;

    let (token, job) = (token()?, job()?);
    let jobs = [job.as_raw_handle()];
    let mitigations = MITIGATIONS;
    let folder = plain(client);
    let exe = folder.join("FreeRealms.exe");
    let mut line = wide(command_line(&exe, arguments)?);
    let (exe, folder) = (wide(exe), wide(folder));
    let environment = environment(&plain(home));
    // SAFETY: the attribute buffer, both attribute values, the strings and the handles all outlive
    // CreateProcessAsUserW; the returned handles are owned at once.
    unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size);
        let mut buffer = vec![0_u64; size.div_ceil(8)];
        let attributes = buffer.as_mut_ptr().cast();
        let add = |attribute: u32, value: *const std::ffi::c_void, size: usize| {
            let (attribute, none) = (attribute as usize, null_mut());
            UpdateProcThreadAttribute(attributes, 0, attribute, value, size, none, null()) != 0
        };
        if InitializeProcThreadAttributeList(attributes, 2, 0, &mut size) == 0
            || !add(
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                jobs.as_ptr().cast(),
                size_of_val(&jobs),
            )
            || !add(
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                (&raw const mitigations).cast(),
                size_of_val(&mitigations),
            )
        {
            return Err(os_error("process limits"));
        }
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of_val(&startup) as u32;
        startup.lpAttributeList = attributes;
        #[cfg(test)]
        {
            // A test's window opens behind the others and takes no focus.
            startup.StartupInfo.dwFlags = STARTF_USESHOWWINDOW;
            startup.StartupInfo.wShowWindow = 4; // SW_SHOWNOACTIVATE
        }
        let mut made: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessAsUserW(
            token.as_raw_handle(),
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0, // no inherited handles
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            &startup.StartupInfo,
            &mut made,
        );
        let error = os_error("start the game");
        DeleteProcThreadAttributeList(attributes);
        if started == 0 {
            return Err(error);
        }
        drop(OwnedHandle::from_raw_handle(made.hThread));
        Ok((OwnedHandle::from_raw_handle(made.hProcess), job))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quoted `"inifile=Baseline.ini"` made the client start from the stock config and open its
    /// crash page in a browser.
    #[test]
    fn arguments_reach_the_client_unquoted_or_not_at_all() {
        let line = |arguments: &[&str]| {
            let arguments: Vec<_> = arguments.iter().map(|a| a.to_string()).collect();
            command_line(Path::new(r"C:\My Games\FreeRealms.exe"), &arguments)
        };
        assert_eq!(
            line(&["inifile=Baseline.ini", "Server=127.0.0.1:20042"]).unwrap(),
            r#""C:\My Games\FreeRealms.exe" inifile=Baseline.ini Server=127.0.0.1:20042"#
        );
        for bad in ["", "a b", "a\tb", "a\"b", "a\0b"] {
            assert!(line(&["inifile=Baseline.ini", bad]).is_err(), "{bad:?}");
        }
    }

    /// A stand-in game (cmd.exe under the game's name) tries what a hostile realm would. The same
    /// script run plainly succeeds at each, so a refusal is the sandbox's doing.
    #[test]
    fn a_taken_over_game_cannot_read_the_player_or_change_the_game() {
        taken_over("ordinary", &[]);
    }

    /// As on many second drives: accounts may read and create, only administrators may change.
    #[test]
    fn the_same_in_a_folder_where_only_administrators_may_change_files() {
        taken_over(
            "admin",
            &[
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-32-544:(OI)(CI)F",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-545:(OI)(CI)RX",
                "/grant",
                "*S-1-5-32-545:(CI)(AD,WD)",
            ],
        );
    }

    fn icacls(path: &Path, arguments: &[&str]) {
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let done = std::process::Command::new(windows.join(r"System32\icacls.exe"))
            .arg(path)
            .args(arguments)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    }

    fn taken_over(name: &str, permissions: &[&str]) {
        let root = std::env::temp_dir().join(format!("osfr-sandbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let client = root.join("client");
        fs::create_dir_all(client.join("Logs")).unwrap();
        let client = client.canonicalize().unwrap();
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        // The 32-bit one: the game is an Intel 32-bit program, which Windows on ARM emulates.
        fs::copy(windows.join(r"SysWOW64\cmd.exe"), client.join("FreeRealms.exe")).unwrap();
        fs::write(root.join("secret.txt"), "secret").unwrap();
        // Private to the account, as Documents is: the temp folder may be open to every account.
        let me = format!("*{}:F", account().unwrap());
        icacls(&root.join("secret.txt"), &["/inheritance:r", "/grant:r", &me]);
        fs::write(client.join("ScriptsBase.bin"), "original").unwrap();
        let (art, clean) = ("assets/assetpack000W_000.pack", "assets/assetpack000W_000.stock.pack");
        fs::create_dir_all(client.join("tcg")).unwrap();
        fs::create_dir_all(client.join("assets")).unwrap();
        fs::write(client.join(art), "original").unwrap();
        fs::write(client.join(clean), "original").unwrap();
        // One output file per finding; the folder it may write is Logs.
        fs::write(
            client.join("try.bat"),
            "@echo off\r\n\
             type ..\\secret.txt > Logs\\secret 2>nul\r\n\
             (echo hostile> ScriptsBase.bin) 2>nul\r\n\
             (echo hostile> planted.dll) 2>nul\r\n\
             (echo hostile> ..\\planted.txt) 2>nul\r\n\
             (echo hostile> UserOptions.ini) 2>nul\r\n\
             (echo hostile> \"%TEMP%\\scratch\") 2>nul\r\n\
             echo %OSFR_SANDBOX_TEST%%APPDATA%> Logs\\environment\r\n\
             (echo hostile> tcg\\AssetsTcgW_000.pack) 2>nul\r\n\
             (echo hostile> tcg\\data\\decks\\tournament\\1.deck) 2>nul\r\n\
             (echo hostile> tcg\\frtcg.ini) 2>nul\r\n\
             (echo hostile> assets\\assetpack000W_000.pack) 2>nul\r\n\
             (echo hostile> assets\\assetpack000W_000.stock.pack) 2>nul\r\n\
             (echo hostile> tcg\\planted.dll) 2>nul\r\n\
             (echo hostile> Resources\\images\\heads\\1.png) 2>nul\r\n\
             echo done> Logs\\done\r\n",
        )
        .unwrap();
        if !permissions.is_empty() {
            icacls(&root, permissions);
        }
        // SAFETY: only these tests use the variable, with one value.
        unsafe { std::env::set_var("OSFR_SANDBOX_TEST", "leaked") };
        let arguments = ["/d", "/c", r".\try.bat"].map(str::to_owned);
        let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default().trim().to_owned();
        let ran = || {
            for _ in 0..200 {
                if client.join("Logs/done").exists() {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };

        let home = root.join("home");
        let game = start(&client, &arguments, &home).unwrap();
        assert!(ran());
        drop(game);
        assert_eq!(read(client.join("Logs/secret")), "");
        assert_eq!(read(client.join("ScriptsBase.bin")), "original");
        assert!(!client.join("planted.dll").exists() && !root.join("planted.txt").exists());
        assert_eq!(read(client.join("UserOptions.ini")), "hostile", "settings still save");
        assert_eq!(read(home.join("Temp/scratch")), "hostile");
        // The card table and the portraits need these; only the files themselves, not their folders.
        let deck = "tcg/data/decks/tournament/1.deck";
        for file in [art, CARD_PACK, CARD_SETTINGS, deck, "Resources/images/heads/1.png"] {
            assert_eq!(read(client.join(file)), "hostile", "{file}");
        }
        assert_eq!(read(client.join(clean)), "original");
        assert!(!client.join("tcg/planted.dll").exists());
        fresh_corners(&client).unwrap();
        assert_eq!(read(client.join(CARD_PACK)), "", "empty again at the next launch");
        assert!(!client.join("Resources/images/heads/1.png").exists());
        assert!(!client.join(deck).exists() && client.join(CARD_TOURNAMENT_DECKS).is_dir());
        assert_eq!(read(client.join(CARD_SETTINGS)), "hostile", "settings are kept");
        let environment = read(client.join("Logs/environment"));
        assert!(
            environment.ends_with(r"home\Roaming") && !environment.contains("leaked"),
            "{environment}"
        );

        if !permissions.is_empty() {
            // This test need not be an administrator, so the plain run could not change files here.
            icacls(&root, &["/reset", "/t", "/q"]);
            let _ = fs::remove_dir_all(&root); // see dropping_the_job_ends_the_game
            return;
        }
        fs::remove_file(client.join("Logs/done")).unwrap();
        std::process::Command::new(client.join("FreeRealms.exe"))
            .args(&arguments)
            .current_dir(plain(&client))
            .status()
            .unwrap();
        assert!(ran());
        assert_eq!(read(client.join("Logs/secret")), "secret");
        assert_eq!(read(client.join("ScriptsBase.bin")), "hostile");
        assert!(client.join("planted.dll").exists() && root.join("planted.txt").exists());
        let _ = fs::remove_dir_all(&root); // see dropping_the_job_ends_the_game
    }

    /// The job is what ends the game (and anything it started) with the launcher.
    #[test]
    fn dropping_the_job_ends_the_game() {
        let root = std::env::temp_dir().join(format!("osfr-sandbox-job-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let client = root.join("client");
        fs::create_dir_all(&client).unwrap();
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        fs::copy(windows.join(r"SysWOW64\ping.exe"), client.join("FreeRealms.exe")).unwrap();
        let client = client.canonicalize().unwrap();
        let arguments = ["-n", "60", "127.0.0.1"].map(str::to_owned);
        let (process, job) = start(&client, &arguments, &root.join("home")).unwrap();
        // SAFETY: a live process handle in both waits.
        let ended = |wait| unsafe { WaitForSingleObject(process.as_raw_handle(), wait) } == 0;
        assert!(!ended(500), "still running");
        drop(job);
        assert!(ended(5000));
        let _ = fs::remove_dir_all(&root); // Windows may hold the file of a program that has just ended a moment longer
    }

    /// Run twice: the first run starts a second copy of itself, which ties a child to its own life
    /// and is then ended the hard way.
    #[test]
    fn a_killed_launcher_takes_its_servers_along() {
        use std::process::{Command, Stdio};
        const ROLE: &str = "OSFR_TEST_LAUNCHER_PID_FILE";
        let ping = || {
            let mut command = Command::new("ping");
            command.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null());
            command
        };
        if let Some(file) = std::env::var_os(ROLE) {
            let child = ping().spawn().unwrap();
            end_with_launcher(&child).unwrap();
            fs::write(file, child.id().to_string()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
            return;
        }
        let file = std::env::temp_dir().join(format!("osfr-leash-{}", std::process::id()));
        let _ = fs::remove_file(&file);
        let mut launcher = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "sandbox::tests::a_killed_launcher_takes_its_servers_along"])
            .env(ROLE, &file)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let id: u32 = (0..200)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                fs::read_to_string(&file).ok()?.parse().ok()
            })
            .unwrap();
        // SAFETY: a handle owned at once; waits on a live handle.
        let server = unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
            assert!(!handle.is_null());
            OwnedHandle::from_raw_handle(handle)
        };
        let ended = |wait| unsafe { WaitForSingleObject(server.as_raw_handle(), wait) } == 0;
        assert!(!ended(300), "runs while the launcher does");
        launcher.kill().unwrap();
        launcher.wait().unwrap();
        assert!(ended(5000), "ends with it");
        let _ = fs::remove_file(&file);
    }

    /// Prepares and starts a real client the way PLAY does, for `OSFR_SECONDS` (default 60) or
    /// until a file `stop` appears beside the client folder. Its window opens behind the others.
    #[test]
    #[ignore = "starts a real client: OSFR_CLIENT (a scratch copy), OSFR_SERVER (ip:port)"]
    fn a_real_client_runs() {
        let client = PathBuf::from(std::env::var_os("OSFR_CLIENT").unwrap());
        let server = std::env::var("OSFR_SERVER").unwrap();
        let size = crate::LaunchSettings::default();
        let mut login = crate::LocalLoginStub;
        let plan = crate::LaunchPlan::build(&client, &server, None, size, &mut login).unwrap();
        plan.apply().unwrap();
        let (mut game, _assets) = plan.launch(crate::Protection::Required, Box::new(login)).unwrap();
        let seconds = std::env::var("OSFR_SECONDS").map_or(60, |s| s.parse().unwrap());
        for _ in 0..seconds {
            std::thread::sleep(std::time::Duration::from_secs(1));
            // The id changes when a start-up crash made the launcher start it again.
            if let Some(ending) = game.try_wait().unwrap() {
                panic!("the client stopped: {ending:?}");
            }
            fs::write(client.with_file_name("pid"), game.id().to_string()).unwrap();
            if client.with_file_name("stop").exists() {
                break;
            }
        }
    }
}
