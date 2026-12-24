//! `freerealms-server`: host a Free Realms Revival server from the command line, on Windows, Linux
//! and macOS. It makes the settings and secrets, runs osfr-gateway and osfr-login as its children,
//! and gives the host the few commands a host needs. docs/Host-from-the-command-line.md is the
//! guide for people.
//!
//! What it holds to: private to this computer unless told otherwise; secrets only in owner-only
//! files, never on a command line or a screen; nobody is an admin until the host says so; the
//! admin service stays on 127.0.0.1; and whatever a player wrote is cleaned before it is shown.
#[path = "freerealms_server/admin.rs"]
mod admin;
#[path = "freerealms_server/api.rs"]
mod api;
#[path = "freerealms_server/backup.rs"]
mod backup;
#[path = "freerealms_server/config.rs"]
mod config;
#[path = "freerealms_server/doctor.rs"]
mod doctor;
#[path = "freerealms_server/files.rs"]
mod files;
#[path = "freerealms_server/game.rs"]
mod game;
#[path = "freerealms_server/mods.rs"]
mod mods;
#[path = "freerealms_server/run.rs"]
mod run;
#[path = "freerealms_server/setup.rs"]
mod setup;
#[path = "freerealms_server/system.rs"]
mod system;

use files::World;
use std::collections::BTreeMap;
use std::path::PathBuf;

const HELP: &str = "\
freerealms-server: host a Free Realms Revival server (unofficial fan project)

First time:
  setup                 answer a few questions; run it again to change something
  run                   start the server; Ctrl+C saves everything and stops
  invite [NAME]         what a friend pastes into the launcher to join

While it runs (from a second window):
  status                is it running, and who can join
  stop                  save everything and stop
  players [--all]       who is playing, or everyone who ever joined
  say TEXT              tell everyone something
  kick NAME             send a player out
  ban NAME [--minutes N] [--reason TEXT]     and: unban NAME
  ban --account N       the account behind a report; also kick, mute, unban, unmute
  mute NAME [--minutes N] [--reason TEXT]    and: unmute NAME
  cheat \"coins 1000\"    run a realm command as your admin character

Any time:
  reports [--all]       what players told you about others, the newest first
  mods                  your mods; also: mods new ID, mods on ID, mods off ID
  mods pack ID          zip a mod's pictures for players, then: mods link ID https://...
  admin add NAME        give someone every power; also: admin remove NAME, admin list
  allow-key NAME KEY    let a new computer play an account
  backup [FOLDER]       copy players, settings and keys (stop the server first)
  restore FOLDER        bring a backup back
  export-game [FILE]    on your home PC: the few game files a rented server needs, as one file
  doctor                find out why something does not work
  registry-entry --owner GITHUB-NAME --region EU --accept-terms [--description TEXT] [--website URL]
                        a file for the public server list; its terms:
                        docs/Server-operator-terms.md

Flags for setup:
  --name NAME           what your server is called
  --private | --friends | --public    only this computer | home network or VPN | the internet
  --address IP          your address, for --friends and --public
  --invited-only | --anyone           who may make an account
  --cheats on|off       may every player cheat on their own character (off: admins only)
  --starting-coins N | --starting-station-cash N
                        what a new character starts with, 0 to 1000000 (or: game)
  --coin-rate N | --xp-rate N         percent of the usual game, 100 to 1000
  --game DIR            your game folder, the one with FreeRealms.exe (it is only read),
                        or the file that export-game made
  --content DIR         the server's world content, if it is not found by itself
  --import launcher     start with the players of your launcher's own world (or a folder)
  --programs DIR        where osfr-gateway and osfr-login are
  --yes                 ask nothing

For every command:
  --data DIR            the server's folder (or set FREEREALMS_SERVER_DATA)
  --allow-root          run as root anyway (not a good idea)";

type Flag = (&'static str, bool);

/// The flag and whether a value follows it.
const COMMON: &[Flag] = &[("--data", true), ("--allow-root", false)];
const SETUP_FLAGS: &[Flag] = &[
    ("--name", true),
    ("--private", false),
    ("--friends", false),
    ("--public", false),
    ("--address", true),
    ("--invited-only", false),
    ("--anyone", false),
    ("--game", true),
    ("--content", true),
    ("--import", true),
    ("--programs", true),
    ("--game-port", true),
    ("--login-port", true),
    ("--account-port", true),
    ("--yes", false),
    ("--cheats", true),
    ("--starting-coins", true),
    ("--starting-station-cash", true),
    ("--coin-rate", true),
    ("--xp-rate", true),
];
const REGISTRY_FLAGS: &[Flag] =
    &[("--owner", true), ("--region", true), ("--description", true), ("--website", true), ("--accept-terms", false)];

pub struct Arguments {
    pub words: Vec<String>,
    flags: BTreeMap<&'static str, String>,
}

impl Arguments {
    /// Words and known flags, `--flag value` or `--flag=value`. An unknown or doubled flag is an
    /// error, so a typing mistake never starts a server other than the one that was meant.
    pub fn parse(arguments: &[String], allowed: &[Flag]) -> Result<Self, String> {
        let (mut words, mut flags) = (Vec::new(), BTreeMap::new());
        let mut left = arguments.iter();
        while let Some(argument) = left.next() {
            if !argument.starts_with("--") {
                words.push(argument.clone());
                continue;
            }
            let (name, joined) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (argument.as_str(), None),
            };
            let (flag, takes_value) = *allowed
                .iter()
                .chain(COMMON)
                .find(|(flag, _)| *flag == name)
                .ok_or(format!("This command has no {}. See: freerealms-server help", system::clean(name)))?;
            let value = match (takes_value, joined) {
                (true, Some(value)) => value,
                (true, None) => left.next().cloned().ok_or(format!("{flag} needs a value after it."))?,
                (false, None) => String::new(),
                (false, Some(_)) => return Err(format!("{flag} takes no value.")),
            };
            if flags.insert(flag, value).is_some() {
                return Err(format!("{flag} is there twice."));
            }
        }
        Ok(Self { words, flags })
    }

    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains_key(flag)
    }

    pub fn get(&self, flag: &str) -> Option<&str> {
        self.flags.get(flag).map(String::as_str)
    }
}

/// `--data`, the environment, then the usual place for this system.
fn data_folder(args: &Arguments) -> Result<PathBuf, String> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let chosen = args.get("--data").filter(|dir| !dir.is_empty()).map(PathBuf::from).or_else(|| set("FREEREALMS_SERVER_DATA"));
    let dir = match chosen {
        Some(dir) => dir,
        None if cfg!(windows) => set("LOCALAPPDATA").ok_or("Say where the server's folder is: --data DIR")?.join("FreeRealmsServer"),
        None => {
            // Where the Linux package keeps it, for the user the service runs as.
            let system = PathBuf::from("/var/lib/free-realms-server");
            if system.join("server.conf").is_file() {
                system
            } else if cfg!(target_os = "macos") {
                set("HOME").ok_or("Say where the server's folder is: --data DIR")?.join("Library/Application Support/FreeRealmsServer")
            } else {
                set("XDG_DATA_HOME")
                    .or_else(|| Some(set("HOME")?.join(".local/share")))
                    .ok_or("Say where the server's folder is: --data DIR")?
                    .join("free-realms-server")
            }
        }
    };
    std::path::absolute(&dir).map_err(|error| format!("The --data folder cannot be used: {error}"))
}

fn main() {
    let arguments: Result<Vec<String>, _> = std::env::args_os().skip(1).map(|word| word.into_string()).collect();
    let result = match arguments {
        Ok(arguments) => command(&arguments),
        Err(_) => Err("One of the words you typed is not readable text.".into()),
    };
    match result {
        Ok(code) => std::process::exit(code.into()),
        Err(error) => {
            // A check's own line breaks stay; anything else is cleaned line by line.
            for line in error.lines() {
                eprintln!("{}", if line.starts_with("  - ") { format!("  {}", system::clean(line)) } else { system::clean(line) });
            }
            std::process::exit(1);
        }
    }
}

fn command(arguments: &[String]) -> Result<u8, String> {
    let name = arguments.first().map_or("help", String::as_str);
    if matches!(name, "help" | "--help" | "-h") || arguments.iter().any(|word| word == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    if matches!(name, "version" | "--version" | "-V") {
        println!("freerealms-server {}", option_env!("OSFR_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")));
        return Ok(0);
    }
    const TIMED: &[Flag] = &[("--minutes", true), ("--reason", true), ("--account", true)];
    // The flags, and how many words (least and most) each command takes.
    let (flags, least, most): (&[Flag], usize, usize) = match name {
        "setup" => (SETUP_FLAGS, 0, 0),
        "run" | "status" | "stop" | "doctor" => (&[], 0, 0),
        "invite" | "backup" => (&[], 0, 1),
        "export-game" => (&[("--game", true)], 0, 1),
        "restore" => (&[("--yes", false)], 1, 1),
        "players" | "reports" => (&[("--all", false)], 0, 0),
        "say" => (&[], 1, usize::MAX),
        "kick" => (&[("--reason", true), ("--account", true)], 0, usize::MAX),
        "ban" | "mute" => (TIMED, 0, usize::MAX),
        "unban" | "unmute" => (&[("--account", true)], 0, usize::MAX),
        "cheat" => (&[("--as", true)], 1, usize::MAX),
        "admin" => (&[], 0, usize::MAX),
        "mods" => (&[], 0, 3),
        "allow-key" => (&[], 2, 2),
        "registry-entry" => (REGISTRY_FLAGS, 0, 0),
        other => return Err(format!("There is no command {}. See: freerealms-server help", system::clean(other))),
    };
    let args = Arguments::parse(&arguments[1..], flags)?;
    if args.words.len() < least {
        return Err(format!("{name} needs more: see freerealms-server help"));
    }
    if args.words.len() > most {
        return Err(format!("{name} does not know what to do with {}. See: freerealms-server help", system::clean(&args.words[most])));
    }
    if system::running_as_root() && !args.has("--allow-root") {
        return Err("Please do not run this as root: a bug in the server would then own the whole computer. Use a normal user, \
            for example: sudo -u free-realms freerealms-server ... (or add --allow-root if you must)"
            .into());
    }
    let world = World { data: data_folder(&args)? };
    // `doctor` lists what is unfinished among the rest, and like all that only tell something moves nothing.
    let tells = matches!(name, "invite" | "registry-entry") || (name == "admin" && args.words.is_empty());
    if tells {
        world.unfinished().map_or(Ok(()), Err)?;
    } else if matches!(name, "setup" | "run" | "backup" | "restore" | "admin" | "allow-key") {
        world.finish_restore()?;
    }
    match name {
        "setup" => setup::setup(&world, &args),
        "run" => run::run(&world),
        "status" => admin::status(&world),
        "stop" => admin::stop(&world),
        "invite" => admin::invite(&world, &args),
        "players" => admin::players(&world, &args),
        "reports" => admin::reports(&world, &args),
        "say" => admin::announce(&world, &args),
        "cheat" => admin::cheat(&world, &args),
        "admin" => admin::admins(&world, &args),
        "allow-key" => admin::allow_key(&world, &args),
        "backup" => backup::backup(&world, &args),
        "restore" => backup::restore(&world, &args),
        "registry-entry" => admin::registry_entry(&world, &args),
        "export-game" => game::export(&args),
        "doctor" => check(&world),
        "mods" => mods::command(&world, &args),
        op => admin::moderate(&world, op, &args),
    }
}

fn check(world: &World) -> Result<u8, String> {
    let config = world.load_config().map_err(|error| world.unfinished().unwrap_or(error))?;
    let found = doctor::examine(world, &config, world.is_running());
    for finding in &found {
        let mark = match finding.level {
            doctor::Level::Good => "ok     ",
            doctor::Level::Note => "note   ",
            doctor::Level::Bad => "PROBLEM",
        };
        let mut lines = finding.text.lines().map(system::clean);
        println!("{mark}  {}", lines.next().unwrap_or_default());
        lines.for_each(|line| println!("         {line}"));
    }
    let bad = found.iter().filter(|finding| finding.level == doctor::Level::Bad).count();
    println!("{}", if bad == 0 { "\nThe server can start.".into() } else { format!("\n{bad} to fix before the server can start.") });
    Ok(u8::from(bad > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str], flags: &[Flag]) -> Result<Arguments, String> {
        Arguments::parse(&words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>(), flags)
    }

    #[test]
    fn flags_are_strict_and_words_keep_their_order() {
        let args = parse(&["Bob", "--data", "x", "Smith", "--name=A = B", "--yes"], SETUP_FLAGS).unwrap();
        assert_eq!(args.words, ["Bob", "Smith"]);
        assert_eq!((args.get("--data"), args.get("--name")), (Some("x"), Some("A = B")));
        assert!(args.has("--yes") && !args.has("--public"));
        for bad in [&["--publc"][..], &["--name"], &["--yes", "--yes"], &["--yes=1"], &["--\u{1b}[31m"]] {
            assert!(parse(bad, SETUP_FLAGS).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn wrong_commands_stop_before_anything_happens() {
        for bad in [&["dance"][..], &["run", "now"], &["kick"], &["restore"], &["allow-key", "bob"], &["status", "--public"]] {
            assert!(command(&bad.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>()).is_err(), "{bad:?}");
        }
    }
}
