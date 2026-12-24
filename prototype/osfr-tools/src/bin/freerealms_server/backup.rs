//! `backup` and `restore`: a plain folder with the settings, the players and the server's keys.
//! The game's own login key is left out, and so is the world content: neither is the host's.
use super::Arguments;
use super::config::Config;
use super::files::{World, copy_tree, hold_saves, swap_in};
use super::run::stamp;
use super::system::{private_dir, write_private};
use osfr_tools::account_store::AccountStore;
use osfr_tools::server_rules;
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

/// The keys that make this server itself. `handoff.key` lives for one run only.
const KEYS: [&str; 3] = ["server.id", "listing.key", "console.json"];

pub fn backup(world: &World, args: &Arguments) -> Result<u8, String> {
    world.load_config()?;
    // The servers save players, accounts and trades in separate files. Only when they are stopped
    // do all of these belong to the same moment.
    world.must_be_stopped("make a backup")?;
    let _lock = world.lock_run()?;
    let _saves = hold_saves(&world.data)?;
    let parent = match args.words.first() {
        Some(dir) => PathBuf::from(dir),
        None => world.backups(),
    };
    let to = save(world, &parent, "backup")?;
    println!("Backup made: {}", to.display());
    println!("Keep it private: it holds the server's secret keys and your players' data.");
    Ok(0)
}

fn save(world: &World, parent: &Path, kind: &str) -> Result<PathBuf, String> {
    let time: String = stamp(super::admin::now()).replace(' ', "-").replace(':', "");
    let to = parent.join(format!("freerealms-{kind}-{time}"));
    if to.exists() {
        return Err(format!("{} is already there. Try again in a second.", to.display()));
    }
    private_dir(&to)?;
    copy_tree(&world.state(), &to.join("state"))?;
    fs::create_dir(to.join("keys")).map_err(|error| format!("Cannot make the backup: {error}"))?;
    for name in KEYS {
        if let Ok(bytes) = fs::read(world.key(name)) {
            write_private(&to.join("keys").join(name), &bytes)?;
        }
    }
    let settings = fs::read(world.config()).map_err(|error| format!("Cannot read the settings: {error}"))?;
    write_private(&to.join("server.conf"), &settings)?;
    Ok(to)
}

pub fn restore(world: &World, args: &Arguments) -> Result<u8, String> {
    let [from] = args.words.as_slice() else {
        return Err("Use: restore FOLDER, with the folder that backup made.".into());
    };
    let from = Path::new(from);
    world.must_be_stopped("restore a backup")?;
    // Everything is checked before anything is replaced.
    Config::load(&from.join("server.conf")).map_err(|error| format!("This is not a backup: {error}"))?;
    // It may be the folder of another server.
    let _source = hold_saves(from)?;
    AccountStore::load(&from.join("state").join("identity.accounts.json"))
        .map_err(|error| format!("The accounts in this backup cannot be read: {error}"))?;
    let keys: Vec<(&str, Vec<u8>)> =
        KEYS.iter().filter_map(|name| Some((*name, fs::read(from.join("keys").join(name)).ok()?))).collect();
    if !keys.iter().any(|(name, bytes)| *name == "server.id" && bytes.len() == 32) {
        return Err("This backup has no server identity (keys/server.id).".into());
    }
    if !args.has("--yes") {
        if !std::io::stdin().is_terminal() {
            return Err("Restoring replaces the players and settings of this server. Add --yes to go on.".into());
        }
        print!("This replaces the players and settings of this server. Type yes to go on: ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        if answer.trim() != "yes" {
            return Err("Stopped. Nothing was changed.".into());
        }
    }
    world.make_private()?;
    let _lock = world.lock_run()?;
    let _saves = hold_saves(&world.data)?;
    if world.config().exists() {
        let kept = save(world, &world.backups(), "before-restore")?;
        println!("What was here is kept in {}", kept.display());
    }
    let fresh = world.data.join("state.new");
    let _ = fs::remove_dir_all(&fresh);
    copy_tree(&from.join("state"), &fresh)?;
    // An older backup does not take the mark of a world that had cheats on away.
    if server_rules::cheats_used(&world.state()) {
        server_rules::remember_cheats(&fresh).map_err(|error| format!("Cannot keep the cheats mark: {error}"))?;
    }
    let _ = fs::remove_file(fresh.join("identity.accounts.json.lock"));
    swap_in(&fresh, &world.state(), false)?;
    private_dir(&world.state())?;
    for (name, bytes) in keys {
        write_private(&world.key(name), &bytes)?;
    }
    let settings = fs::read(from.join("server.conf")).map_err(|error| format!("Cannot read the settings: {error}"))?;
    write_private(&world.config(), &settings)?;
    println!("Restored. Check it with: freerealms-server doctor");
    Ok(0)
}
