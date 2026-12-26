//! `doctor`: every reason the server might not start or not be reached, each with what to do.
//! `run` refuses to start on the same list, so both always agree.
use super::config::{Access, Config, PORTS};
use super::files::{LOCALE, TABLES, World};
use super::system::check_private;
use std::fs;
use std::io::ErrorKind;
use std::net::{TcpListener, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SERVERS: [&str; 2] = ["osfr-gateway", "osfr-login"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Good,
    /// Worth knowing; the server still starts.
    Note,
    /// The server cannot start.
    Bad,
}

pub struct Finding {
    pub level: Level,
    pub text: String,
}

fn good(text: impl Into<String>) -> Finding {
    Finding { level: Level::Good, text: text.into() }
}
fn note(text: impl Into<String>) -> Finding {
    Finding { level: Level::Note, text: text.into() }
}
fn bad(text: impl Into<String>) -> Finding {
    Finding { level: Level::Bad, text: text.into() }
}

/// The folder with the servers: the settings' own choice, else beside this program.
pub fn program(config: &Config, name: &str) -> Result<PathBuf, String> {
    let dir = match &config.programs {
        Some(dir) => dir.clone(),
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.to_owned()))
            .ok_or("Cannot tell which folder this program is in.")?,
    };
    Ok(dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

pub fn examine(world: &World, config: &Config, running: bool) -> Vec<Finding> {
    let mut found = vec![good(format!("Settings: {}", world.config().display()))];
    match SERVERS.map(|name| program(config, name)) {
        [Ok(gateway), Ok(login)] => match [&gateway, &login].iter().find(|path| !path.is_file()) {
            None => found.push(good("Server programs are there.")),
            Some(path) => found.push(bad(format!(
                "Missing program: {}. Unpack the whole server download again, and keep its files together.",
                path.display()
            ))),
        },
        _ => found.push(bad("Cannot tell which folder this program is in.")),
    }
    files(world, &mut found);
    if let Some(message) = world.unfinished() {
        found.push(bad(message));
    } else if world.accounts().exists() {
        match world.load_accounts() {
            Ok(_) => found.push(good("Accounts can be read.")),
            Err(error) => found.push(bad(format!("{error}. Bring them back with: freerealms-server restore FOLDER"))),
        }
    }
    if world.previous().exists() && world.unfinished().is_none() {
        found.push(note("An earlier world is still in state.previous. The next start or setup moves it to the backups."));
    }
    let folders = ["", "state", "keys", "run", "reports"].map(|name| world.data.join(name));
    match folders.iter().filter(|dir| dir.exists()).find_map(|dir| check_private(dir).err()) {
        None => found.push(good("Only you can open the server's keys, saves and player reports.")),
        Some(error) => found.push(bad(format!("{error} Run setup again: it repairs this, or says why it cannot."))),
    }
    if running {
        found.push(good("The server is running, so its ports are in use as they should be."));
    } else {
        ports(config, &mut found);
    }
    clock(world, &mut found);
    reach(config, &mut found);
    found
}

fn files(world: &World, found: &mut Vec<Finding>) {
    if world.content().join("startup").is_dir() && world.content().join("npcs").is_dir() {
        found.push(good("World content is there."));
    } else {
        found.push(bad(format!(
            "The world content is missing from {}. On Windows, unpack the whole server download again, keep its files \
             together, and run setup again. On Linux, run prepare.py from the server download. Or name a folder \
             that has it: freerealms-server setup --content DIR",
            world.content().display()
        )));
    }
    if !world.terrain().is_dir() {
        found.push(note("There is no terrain folder. The server runs without it, but creatures may walk through hills."));
    }
    let missing: Vec<&str> = TABLES.iter().copied().filter(|table| !world.resources().join(table).is_file()).collect();
    let key = fs::metadata(world.login_key()).is_ok_and(|key| key.len() == 16);
    if missing.is_empty() && key && world.locale().join(LOCALE).is_file() {
        match osfr_tools::identity::Resources::load(&world.resources()) {
            Ok(_) => found.push(good("Data from your own game is there.")),
            Err(error) => found.push(bad(format!(
                "The data from your game cannot be used ({error}). Copy it again: freerealms-server setup --game DIR"
            ))),
        }
    } else {
        found.push(bad(
            "Data from your own copy of the game is missing: three things the server may not ship, namely the \
             Resources folder, the English text in the locale folder, and the login key inside FreeRealms.exe. \
             Copy them with: freerealms-server setup --game DIR (the folder with FreeRealms.exe)",
        ));
    }
}

fn ports(config: &Config, found: &mut Vec<Finding>) {
    let before = found.len();
    let [game, login, accounts] = [0, 1, 2].map(|at| config.listen(at));
    // The sockets close again at once; nothing is sent.
    let tries = [
        ("UDP", game, UdpSocket::bind(game).map(drop)),
        ("UDP", login, UdpSocket::bind(login).map(drop)),
        ("TCP", accounts, TcpListener::bind(accounts).map(drop)),
    ];
    for (kind, address, tried) in tries {
        match tried.map_err(|error| (error.kind(), error)) {
            Ok(()) => {}
            Err((ErrorKind::AddrNotAvailable, _)) => {
                found.push(bad(format!(
                    "This computer does not have the address {} (any more). Look up its current one and run: \
                     freerealms-server setup --friends --address IP",
                    address.ip()
                )));
                return;
            }
            Err((ErrorKind::AddrInUse, _)) => found.push(bad(format!(
                "{kind} port {} is taken. Is the launcher playing or hosting, or is another server running? Close that first.",
                address.port()
            ))),
            Err((_, error)) => found.push(bad(format!("{kind} port {} cannot be opened: {error}", address.port()))),
        }
    }
    if found.len() == before {
        found.push(good(format!(
            "Ports are free: UDP {} (game), UDP {} (login), TCP {} (accounts).",
            config.ports[0], config.ports[1], config.ports[2]
        )));
    }
}

/// Seasons and bans follow the clock. The first is this program's own age.
fn clock(world: &World, found: &mut Vec<Finding>) {
    const WRITTEN: u64 = 1_797_800_000; // December 2026
    let now = SystemTime::now();
    let saved = fs::metadata(world.accounts()).and_then(|file| file.modified()).ok();
    if now < UNIX_EPOCH + Duration::from_secs(WRITTEN) {
        found.push(note("This computer's clock is wrong: it is behind the date this program was made. Set it, or events and bans go wrong."));
    } else if saved.is_some_and(|saved| saved > now + Duration::from_secs(3600)) {
        found.push(note("The clock jumped back: your saves are from the future. Set the right time, or events and bans go wrong."));
    } else {
        found.push(good("The clock looks right."));
    }
}

fn reach(config: &Config, found: &mut Vec<Finding>) {
    let [game, login, accounts] = config.ports;
    match config.access {
        Access::Private => found.push(good("Private: only this computer can join.")),
        Access::Friends => found.push(note(format!(
            "Friends on your network or VPN can join. If they cannot, allow UDP {game}, UDP {login} and TCP {accounts} \
             in this computer's firewall, for private networks only."
        ))),
        Access::Public => found.push(note(format!(
            "Open to the internet. Your router and firewall must let in UDP {game}, UDP {login} and TCP {accounts}, and \
             nothing else. This program cannot test that from the inside: ask a friend to join."
        ))),
    }
    if config.access != Access::Private && config.ports[1..] != PORTS[1..] {
        found.push(note("Friends' launchers expect ports 20042 and 20043. With other ports, send them the details `invite` prints (a launcher older than this server needs the account address typed in Settings), and the public list refuses the server."));
    }
}
