//! Characters from the packages. The app that runs the Windows launcher in Wine keeps the player's realm,
//! keys and game in its Windows folder; this native launcher has folders of its own. While it has no
//! characters it offers to copy the others, as the packages do between their two Wines. The Windows folder
//! stays as it is, and after the copy the two are separate.
use crate::{Result, platform, wine};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};

/// The launcher's login for the player's own realm (`main.rs`).
const LOCAL_PROFILE: &str = "local-realm";

/// The two folders of the Windows launcher, in the Windows folder of one user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    local: PathBuf,
    roaming: PathBuf,
}

/// Whether a world is here or on its way in: a move that was cut off can leave only `state.ready` or
/// `state.replaced`, and the next start finishes it. The empty folders and locks of a refused one are none.
pub fn has_world(root: &Path) -> bool {
    ["state", "state.ready", "state.replaced"].iter().any(|name| holds_files(&root.join("server").join(name)))
}

/// A folder that cannot be read counts: nothing may take its place.
fn holds_files(folder: &Path) -> bool {
    let files = match fs::read_dir(folder) {
        Ok(files) => files,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    files.flatten().any(|entry| match entry.file_type() {
        Ok(kind) if kind.is_dir() => holds_files(&entry.path()),
        _ => !entry.file_name().to_string_lossy().ends_with(".lock"),
    })
}

/// The characters to offer to a launcher whose files are in `root`. `None` when it has its own.
pub fn find(root: &Path) -> Option<Found> {
    if !platform::USES_WINE || has_world(root) {
        return None;
    }
    wine::windows_folders().iter().find_map(|prefix| in_prefix(prefix))
}

fn in_prefix(prefix: &Path) -> Option<Found> {
    fs::read_dir(prefix.join("drive_c/users")).ok()?.flatten().find_map(|user| {
        let part = |name: &str| user.path().join("AppData").join(name).join("FreeRealmsExpanded");
        let found = Found { local: part("Local"), roaming: part("Roaming") };
        found.local.join("server/state").is_dir().then_some(found)
    })
}

/// Held while this launcher's own world is made or replaced, by a copy, a start or a move from the phone:
/// one launcher window at a time.
pub struct Making(Option<File>);

/// Closing the file alone would not do: a program that starts at that moment still has a copy of it.
impl Drop for Making {
    fn drop(&mut self) {
        let _ = self.0.as_ref().map(File::unlock);
    }
}

impl Making {
    fn take(root: &Path) -> Result<Self> {
        let disk = |error: std::io::Error| format!("Could not make the launcher's folder: {error}");
        fs::create_dir_all(root).map_err(disk)?;
        let lock = root.join("world.lock");
        platform::make_writable(&lock); // a copied folder may have it read-only
        // Windows does not lock a file that is open for adding alone.
        let file = File::options().create(true).read(true).append(true).open(lock).map_err(disk)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(Some(file))),
            Err(fs::TryLockError::WouldBlock) => Err("Another launcher window is copying, starting or moving your world right now. Wait until it is done, then try again.".into()),
            Err(fs::TryLockError::Error(_)) => Ok(Self(None)), // a disk without locks must not stop the game
        }
    }
}

/// Before our own world starts, or another one takes its place. `new`: the player chose to start without the characters of the other app, so
/// a world that is here by now is another launcher's, and the player hears that first.
pub fn starting(root: &Path, new: bool) -> Result<Making> {
    let making = Making::take(root)?;
    if new && has_world(root) {
        return Err("The world was not started. Another launcher window has made one here in the meantime, new or with your copied characters. Press PLAY to play that one.".into());
    }
    Ok(making)
}

/// Whether the Windows launcher, its servers or its game run: they may be writing.
fn in_use() -> bool {
    #[cfg(unix)]
    // SAFETY: getuid only reads this process's user id.
    let user = unsafe { libc::getuid() }.to_string();
    #[cfg(not(unix))]
    let user = String::new();
    let programs = r"(osfr-(launcher|gateway|login|account)|FreeRealms)\.exe";
    Command::new("pgrep").args(["-U", &user, "-f", programs]).output().is_ok_and(|out| out.status.success())
}

/// Copy characters, server identity, keys and, when there is none, the game to `root` and `config`. All or
/// nothing, and only while there is no world here. Returns the Windows launcher's settings that also make sense here.
pub fn copy(found: &Found, root: &Path, config: &Path) -> Result<serde_json::Value> {
    const RUNNING: &str = "Free Realms is running in the other app. Close the game and its launcher first, then try again.";
    copy_then(found, root, config, || if in_use() { Err(RUNNING.into()) } else { Ok(()) })
}

/// `still_good` is asked before the copy and after it. A world that is here comes first: the game that runs
/// may be the one that another launcher window started in it.
fn copy_then(found: &Found, root: &Path, config: &Path, still_good: impl Fn() -> Result<()>) -> Result<serde_json::Value> {
    let _making = Making::take(root)?;
    let state = root.join("server/state");
    let still_none = || match has_world(root) {
        true => Err("Nothing was copied. Another launcher window has made a world here in the meantime, new or with your copied characters. PLAY starts that one. The other app still has its characters.".to_owned()),
        false => Ok(()),
    };
    still_none()?;
    still_good()?;
    let own = config.join("profiles").join(LOCAL_PROFILE);
    let mut parts = vec![
        (found.local.join("client"), root.join("client")),
        (found.local.join("server/keys"), root.join("server/keys")),
    ];
    for profile in fs::read_dir(found.roaming.join("profiles")).into_iter().flatten().flatten() {
        parts.push((profile.path(), config.join("profiles").join(profile.file_name())));
    }
    // The characters come last: where they are, the copy is complete.
    parts.push((found.local.join("server/state"), state.clone()));
    let beside = |to: &Path, ending: &str| {
        let mut name = to.as_os_str().to_owned();
        name.push(ending);
        PathBuf::from(name)
    };
    let clear = || parts.iter().for_each(|(_, to)| drop(fs::remove_dir_all(beside(to, ".copying"))));
    clear(); // from a copy that was cut off
    let disk = |error: std::io::Error| format!("The copy did not work, and nothing was kept of it: {error}");
    let mut placed: Vec<&Path> = Vec::new();
    // Where the key goes that was here. One from an earlier copy stays too.
    let aside = (1..)
        .map(|n| beside(&own, &if n == 1 { ".before-copy".to_owned() } else { format!(".before-copy-{n}") }))
        .find(|path| fs::symlink_metadata(path).is_err())
        .unwrap_or_default();
    let mut run = || -> Result<()> {
        // What is here stays. Only the key of our own realm makes room for the one that the characters
        // belong to: without characters it opens nothing. It is kept beside it.
        let wanted: Vec<_> = parts.iter().filter(|(from, to)| from.is_dir() && (!to.exists() || *to == own || *to == state)).collect();
        for (from, to) in &wanted {
            // The folder itself may be a link to another disk; what it leads to is copied.
            tree(&from.canonicalize().map_err(disk)?, &beside(to, ".copying"), to.starts_with(config))?;
        }
        still_good()?;
        still_none()?;
        for (_, to) in wanted {
            if *to == own && to.exists() {
                fs::rename(to, &aside).map_err(disk)?;
            } else if *to == state && to.exists() {
                fs::remove_dir_all(to).map_err(disk)?; // no world, as was just seen
            } else if to.exists() {
                continue; // a game downloaded in the meantime
            }
            fs::rename(beside(to, ".copying"), to).map_err(disk)?;
            placed.push(to);
        }
        Ok(())
    };
    if let Err(error) = run() {
        for to in placed {
            let _ = fs::remove_dir_all(to); // our own copies
        }
        if !own.exists() {
            let _ = fs::rename(&aside, &own);
        }
        clear();
        return Err(error);
    }
    clear();
    match crate::release::bring_files(&found.local.join("server"), &root.join("server")) {
        Ok(files) => log::info!("{files} server files came along"),
        Err(error) => log::warn!("the server is downloaded whole: {error}"),
    }
    let read = fs::read(found.roaming.join("launcher.json")).ok();
    let mut settings: serde_json::Value = read.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    if let Some(settings) = settings.as_object_mut() {
        for key in ["client", "wine", "download_pending", "window_fitted"] {
            settings.remove(key); // Windows paths, and what belongs to the other install
        }
    }
    Ok(settings)
}

/// Copy a folder. The copies share the disk space with the originals where the disk can do that. A link
/// in it would lead both to the same files, or nowhere, so it stops the copy.
fn tree(from: &Path, to: &Path, private: bool) -> Result<()> {
    let disk = |error: std::io::Error| format!("The copy did not work, and nothing was kept of it: {}: {error}", from.display());
    fs::create_dir_all(to).map_err(disk)?;
    for entry in fs::read_dir(from).map_err(disk)? {
        let entry = entry.map_err(disk)?;
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(disk)?;
        if kind.is_dir() {
            tree(&path, &to, private)?;
        } else if kind.is_file() {
            fs::copy(&path, &to).map_err(disk)?;
            #[cfg(unix)]
            if private {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&to, fs::Permissions::from_mode(0o600)).map_err(disk)?;
            }
        } else {
            return Err(format!("Nothing was copied: there is a link in the other folder, and both would use the same files. The link: {}", path.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_of_the_packages_are_copied_whole_or_not_at_all() {
        let top = std::env::temp_dir().join(format!("osfr-bring-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let user = top.join("prefix/drive_c/users/me/AppData");
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(user.join("Local/FreeRealmsExpanded/server/state/characters/1.json"), "hero");
        write(user.join("Local/FreeRealmsExpanded/client/FreeRealms.exe"), "game");
        write(user.join("Local/FreeRealmsExpanded/server/content/quests/1.json"), "{}");
        write(user.join("Local/FreeRealmsExpanded/server/bin/osfr-gateway.exe"), "MZ");
        let file = |path: &str| serde_json::json!({"path": path, "size": 2, "sha256": "ab".repeat(32), "asset": "a"});
        let list = serde_json::json!({"version": 1, "tag": "v0.6.0", "files": [file("content/quests/1.json"), file("bin/osfr-gateway.exe"), file("content/gone.json")]});
        write(user.join("Local/FreeRealmsExpanded/server/.osfr-release.json"), &list.to_string());
        write(user.join("Roaming/FreeRealmsExpanded/profiles/local-realm/key.ed25519"), "key");
        write(user.join("Roaming/FreeRealmsExpanded/launcher.json"), r#"{"client":"C:\\x","realm_name":"Mine"}"#);
        let (root, config) = (top.join("root"), top.join("config"));
        write(user.join("Roaming/FreeRealmsExpanded/profiles/friend/key.ed25519"), "theirs");
        write(config.join("profiles/local-realm/key.ed25519"), "unused");
        write(config.join("profiles/friend/key.ed25519"), "mine");
        write(config.join("profiles/local-realm.before-copy/key.ed25519"), "older");
        let found = in_prefix(&top.join("prefix")).unwrap();
        let key = config.join("profiles/local-realm/key.ed25519");

        assert!(copy_then(&found, &root, &config, || Err("the game was started".into())).is_err());
        assert!(!root.join("client").exists() && !root.join("server/state").exists());
        assert_eq!(fs::read_to_string(&key).unwrap(), "unused");

        let settings = copy_then(&found, &root, &config, || Ok(())).unwrap();
        assert_eq!(settings, serde_json::json!({"realm_name": "Mine"}));
        assert_eq!(fs::read_to_string(root.join("server/state/characters/1.json")).unwrap(), "hero");
        assert_eq!(fs::read_to_string(&key).unwrap(), "key");
        assert!(root.join("client/FreeRealms.exe").is_file() && user.join("Local/FreeRealmsExpanded/client/FreeRealms.exe").is_file());
        // The server's data came along with its list, so that PLAY need not download it again; its Windows programs did not.
        assert!(root.join("server/content/quests/1.json").is_file() && root.join("server/.osfr-release.json").is_file());
        assert!(!root.join("server/bin").exists() && !root.join("server/keys/new.key").exists());
        assert_eq!(fs::read_to_string(config.join("profiles/friend/key.ed25519")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(config.join("profiles/local-realm.before-copy-2/key.ed25519")).unwrap(), "unused");
        assert_eq!(fs::read_to_string(config.join("profiles/local-realm.before-copy/key.ed25519")).unwrap(), "older");
        fs::remove_dir_all(&top).unwrap();
    }

    /// The first world of this launcher came from the phone, and the launcher ended between the two moves.
    /// The other app's characters and key must not take its place. What a refused move leaves is no world.
    #[test]
    fn a_world_on_its_way_in_counts_and_the_rest_of_a_refused_one_does_not() {
        let top = std::env::temp_dir().join(format!("osfr-cut-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let user = top.join("prefix/drive_c/users/me/AppData");
        write(user.join("Local/FreeRealmsExpanded/server/state/1.json"), "copied");
        write(user.join("Roaming/FreeRealmsExpanded/profiles/local-realm/key"), "copied");
        let found = in_prefix(&top.join("prefix")).unwrap();
        for left in ["state.ready", "state.replaced"] {
            let (root, config) = (top.join(left), top.join(left).join("config"));
            write(root.join("server").join(left).join("1.json"), "from the phone");
            write(config.join("profiles/local-realm/key"), "mine");
            assert!(has_world(&root) && find(&root).is_none());
            assert!(copy_then(&found, &root, &config, || Ok(())).unwrap_err().starts_with("Nothing was copied."));
            assert_eq!(fs::read_to_string(config.join("profiles/local-realm/key")).unwrap(), "mine");
            assert!(starting(&root, true).is_err());
        }
        let root = top.join("refused");
        write(root.join("server/state/characters/.osfr-gateway.lock"), "");
        write(root.join("server/state/character.json.gateway.lock"), "");
        assert!(!has_world(&root) && starting(&root, true).is_ok());
        copy_then(&found, &root, &root.join("config"), || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(root.join("server/state/1.json")).unwrap(), "copied");
        fs::remove_dir_all(&top).unwrap();
    }

    /// Two launchers show the offer. Whoever is first makes the world; the other one changes nothing.
    #[test]
    fn of_two_launchers_only_one_makes_the_world() {
        let top = std::env::temp_dir().join(format!("osfr-two-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let user = top.join("prefix/drive_c/users/me/AppData");
        write(user.join("Local/FreeRealmsExpanded/server/state/1.json"), "copied");
        write(user.join("Local/FreeRealmsExpanded/client/FreeRealms.exe"), "game");
        write(user.join("Roaming/FreeRealmsExpanded/profiles/local-realm/key"), "copied");
        let found = in_prefix(&top.join("prefix")).unwrap();
        let read = |path: PathBuf| fs::read_to_string(path).unwrap();
        let folders = |name: &str| (top.join(name).join("root"), top.join(name).join("config"));

        // Another copy and a first start while a copy runs, and after it.
        let (root, config) = folders("copy");
        copy_then(&found, &root, &config, || {
            assert!(copy_then(&found, &root, &config, || Ok(())).unwrap_err().contains("right now"));
            assert!(starting(&root, true).is_err_and(|error| error.contains("right now")));
            Ok(())
        })
        .unwrap();
        assert!(copy_then(&found, &root, &config, || Ok(())).unwrap_err().starts_with("Nothing was copied."));
        assert!(starting(&root, true).is_err_and(|error| error.starts_with("The world was not started.")));
        assert!(starting(&root, false).is_ok());
        assert_eq!((read(root.join("server/state/1.json")), read(config.join("profiles/local-realm/key"))), ("copied".into(), "copied".into()));
        assert!(root.join("client/FreeRealms.exe").is_file() && !config.join("profiles/local-realm.before-copy").exists());

        // A copy while a world starts for the first time, and after it.
        let (root, config) = folders("start");
        let making = starting(&root, true).unwrap();
        write(config.join("profiles/local-realm/key"), "new");
        assert!(copy_then(&found, &root, &config, || Ok(())).unwrap_err().contains("right now"));
        write(root.join("server/state/1.json"), "new");
        drop(making);
        assert!(copy_then(&found, &root, &config, || Ok(())).unwrap_err().starts_with("Nothing was copied."));
        // Also while the game runs in that new world: it is not the other app that runs.
        #[cfg(unix)]
        {
            let mut game = Command::new("sh").args(["-c", "read end; :", "FreeRealms.exe"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
            let refused = copy(&found, &root, &config);
            drop(game.stdin.take());
            game.wait().unwrap();
            assert!(refused.unwrap_err().starts_with("Nothing was copied."));
        }
        assert_eq!((read(root.join("server/state/1.json")), read(config.join("profiles/local-realm/key"))), ("new".into(), "new".into()));

        // Real threads at once: exactly one of three.
        let (root, config) = folders("race");
        let gate = std::sync::Barrier::new(3);
        let start = || {
            gate.wait();
            let _making = starting(&root, true)?;
            write(config.join("profiles/local-realm/key"), "new");
            write(root.join("server/state/1.json"), "new");
            Ok::<_, String>(())
        };
        let copy = || {
            gate.wait();
            copy_then(&found, &root, &config, || Ok(())).map(drop)
        };
        let won = std::thread::scope(|scope| {
            let all = [scope.spawn(start), scope.spawn(copy), scope.spawn(copy)];
            all.into_iter().map(|one| one.join().unwrap()).filter(Result::is_ok).count()
        });
        assert_eq!(won, 1);
        assert_eq!(read(root.join("server/state/1.json")), read(config.join("profiles/local-realm/key")));
        fs::remove_dir_all(&top).unwrap();
    }
}
