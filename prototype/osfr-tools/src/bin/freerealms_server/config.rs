//! The one settings file, `server.conf`: `key = value` lines a person can read and change. Every
//! value is checked here, on each load, because the file may have been edited by hand.
use osfr_tools::net_policy::is_private_network;
use osfr_tools::server_rules::{self, ServerRules};
use std::collections::BTreeMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

/// The launcher's fixed ports (`launcher/src/local.rs`). Friends' launchers expect them.
pub const PORTS: [u16; 3] = [20041, 20042, 20043];
/// The login server's own number, too (`osfr-login --new-accounts-per-address`).
pub const NEW_ACCOUNTS: u16 = 3;
const MAX_CONFIG: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Only this computer.
    Private,
    /// The home network or a VPN, on one private address.
    Friends,
    /// Everyone on the internet.
    Public,
}

impl Access {
    pub fn word(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Friends => "friends",
            Self::Public => "public",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub access: Access,
    /// Where players reach the server; `None` exactly when it is private.
    pub address: Option<Ipv4Addr>,
    /// Only handles added with `invite NAME` may make an account.
    pub invited_only: bool,
    pub max_players: u16,
    pub max_accounts: u16,
    /// New accounts from one internet address at once; then one more every 20 minutes.
    pub new_accounts_per_address: u16,
    /// Game (UDP), login (UDP), accounts (TCP).
    pub ports: [u16; 3],
    /// The folder with `osfr-gateway` and `osfr-login`; `None` is beside this program.
    pub programs: Option<PathBuf>,
    pub rules: ServerRules,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: "My Realm".into(),
            access: Access::Private,
            address: None,
            invited_only: false,
            max_players: 16,
            max_accounts: 64,
            new_accounts_per_address: NEW_ACCOUNTS,
            ports: PORTS,
            programs: None,
            rules: ServerRules::default(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_CONFIG + 1).read_to_string(&mut text))
            .map_err(|error| format!("Cannot read the settings file {}: {error}", path.display()))?;
        if text.len() as u64 > MAX_CONFIG {
            return Err(format!("The settings file {} is far too large.", path.display()));
        }
        Self::parse(&text).map_err(|error| format!("Settings file {}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        for (at, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let (line, at) = (line.trim(), at + 1);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or(format!("line {at} must look like: name = value"))?;
            let (key, value) = (key.trim(), value.trim());
            if value.chars().any(char::is_control) {
                return Err(format!("line {at} holds a control character."));
            }
            if !KEYS.contains(&key) && !server_rules::KEYS.contains(&key) {
                let known = [&KEYS[..], &server_rules::KEYS].concat().join(", ");
                return Err(format!("line {at} is not a setting this program knows. It knows: {known}."));
            }
            if values.insert(key, value).is_some() {
                return Err(format!("line {at} sets {key} a second time."));
            }
        }
        let get = |key: &str| values.get(key).copied().filter(|value| !value.is_empty());
        let mut config = Self::default();
        if let Some(name) = get("name") {
            config.name = realm_name(name)?;
        }
        config.access = match get("access") {
            None | Some("private") => Access::Private,
            Some("friends") => Access::Friends,
            Some("public") => Access::Public,
            Some(_) => return Err("access must be private, friends or public.".into()),
        };
        config.address = match get("address") {
            Some(text) => Some(address(config.access, text)?),
            None if config.access == Access::Private => None,
            None => return Err(format!("access = {} also needs an address.", config.access.word())),
        };
        config.invited_only = match get("accounts") {
            Some("invited") => true,
            Some("anyone") => false,
            None => config.access == Access::Public,
            Some(_) => return Err("accounts must be anyone or invited.".into()),
        };
        let number = |key: &str, default: u16, least: u16, most: u16| match get(key) {
            None => Ok(default),
            Some(text) => text
                .parse::<u16>()
                .ok()
                .filter(|n| (least..=most).contains(n))
                .ok_or(format!("{key} must be a number from {least} to {most}.")),
        };
        config.max_players = number("max_players", config.max_players, 1, 1024)?;
        config.max_accounts = number("max_accounts", config.max_accounts, 1, 10_000)?;
        config.new_accounts_per_address = number("new_accounts_per_address", NEW_ACCOUNTS, 1, 50)?;
        for (port, key) in config.ports.iter_mut().zip(["game_port", "login_port", "account_port"]) {
            *port = number(key, *port, 1024, u16::MAX)?;
        }
        let [game, login, accounts] = config.ports;
        if game == login || login == accounts || game == accounts {
            return Err("game_port, login_port and account_port must be three different numbers.".into());
        }
        if let Some(programs) = get("programs") {
            let programs = PathBuf::from(programs);
            if !programs.is_absolute() {
                return Err("programs must be a full path, starting at the drive or at /.".into());
            }
            config.programs = Some(programs);
        }
        for key in server_rules::KEYS {
            config.rules.set(key, get(key).unwrap_or_default())?;
        }
        Ok(config)
    }

    pub fn text(&self) -> String {
        let [game, login, accounts] = self.ports;
        let [cheats, coins, station_cash, coin_rate, xp_rate] = self.rules.values();
        format!(
            "# Free Realms Revival server settings (unofficial fan project).\n\
             # Change a line and start the server again, or run: freerealms-server setup\n\
             \n\
             name = {}\n\
             \n\
             # private: only this computer. friends: your home network or VPN. public: the whole internet.\n\
             access = {}\n\
             # Where players reach you: this computer's own network address, or your internet address.\n\
             address = {}\n\
             \n\
             # Who may make an account: anyone, or invited (only names added with: freerealms-server invite NAME)\n\
             accounts = {}\n\
             max_players = {}\n\
             max_accounts = {}\n\
             # With accounts = anyone: new accounts from one internet connection at once, 1 to 50.\n\
             # Then one more every 20 minutes. Raise it for a large family or a club.\n\
             new_accounts_per_address = {}\n\
             \n\
             # on: every player may give their own character levels, coins and items, and move around.\n\
             # Once on, this world is marked \"cheats have been used\" for good. off: only admins may.\n\
             cheats = {cheats}\n\
             # What a new character starts with, 0 to 1000000. Empty: the game's own start.\n\
             starting_coins = {coins}\n\
             starting_station_cash = {station_cash}\n\
             # Coins and XP earned, in percent of the usual game: 100 to 1000 (200 is double).\n\
             coin_rate = {coin_rate}\n\
             xp_rate = {xp_rate}\n\
             \n\
             # Leave the ports alone unless you must: other launchers expect these.\n\
             game_port = {game}\n\
             login_port = {login}\n\
             account_port = {accounts}\n\
             \n\
             # The folder with osfr-gateway and osfr-login. Empty: beside freerealms-server.\n\
             programs = {}\n",
            self.name,
            self.access.word(),
            self.address.map(|ip| ip.to_string()).unwrap_or_default(),
            if self.invited_only { "invited" } else { "anyone" },
            self.max_players,
            self.max_accounts,
            self.new_accounts_per_address,
            self.programs.as_ref().map(|dir| dir.display().to_string()).unwrap_or_default(),
        )
    }

    /// The address both servers listen on. The wildcard only when public was chosen.
    pub fn bind(&self) -> IpAddr {
        match self.access {
            Access::Private => Ipv4Addr::LOCALHOST.into(),
            Access::Friends => self.address.unwrap_or(Ipv4Addr::LOCALHOST).into(),
            Access::Public => Ipv4Addr::UNSPECIFIED.into(),
        }
    }

    pub fn listen(&self, port: usize) -> SocketAddr {
        SocketAddr::new(self.bind(), self.ports[port])
    }

    /// Where players reach a port from outside.
    pub fn reach(&self, port: usize) -> SocketAddr {
        SocketAddr::new(self.address.unwrap_or(Ipv4Addr::LOCALHOST).into(), self.ports[port])
    }
}

const KEYS: [&str; 11] = [
    "name",
    "access",
    "address",
    "accounts",
    "max_players",
    "max_accounts",
    "new_accounts_per_address",
    "game_port",
    "login_port",
    "account_port",
    "programs",
];

/// The public server list's rule for names (`servers/schema/server.schema.json`), so any name
/// that is accepted here can be listed later.
pub fn realm_name(name: &str) -> Result<String, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || " '&!?.,:()_-".contains(c);
    if (3..=32).contains(&name.len())
        && name.chars().all(plain)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.contains("  ")
        && !name.ends_with(' ')
    {
        Ok(name.to_owned())
    } else {
        Err("the name must be 3 to 32 plain letters, digits, spaces and simple punctuation.".into())
    }
}

/// The one address that fits the chosen access.
pub fn address(access: Access, text: &str) -> Result<Ipv4Addr, String> {
    let ip: Ipv4Addr = text
        .parse()
        .map_err(|_| "the address must be four numbers with dots, like 192.168.1.20 (no name, no port).")?;
    match access {
        Access::Private => Err("a private server has no address. Choose friends or public, or leave it empty.".into()),
        Access::Friends if is_private_network(ip.into()) && !ip.is_link_local() => Ok(ip),
        Access::Friends => Err(format!(
            "{ip} is not a home network or VPN address. Those start with 192.168, 10, 172.16 to 172.31, or 100.64 to 100.127."
        )),
        Access::Public if is_public(ip) => Ok(ip),
        Access::Public => Err(format!("{ip} is not an internet address that others can reach.")),
    }
}

fn is_public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(is_private_network(ip.into())
        || ip.is_loopback()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a, b, c) == (192, 0, 0)
        || (a == 198 && (b == 18 || b == 19)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_is_private_and_a_written_one_reads_back() {
        let empty = Config::parse("# nothing\n").unwrap();
        assert_eq!(empty, Config::default());
        assert!(empty.bind().is_loopback());
        let public = Config {
            name: "Housing Party".into(),
            access: Access::Public,
            address: Some("8.8.4.4".parse().unwrap()),
            invited_only: true,
            max_players: 40,
            new_accounts_per_address: 50,
            ports: [21041, 21042, 21043],
            programs: Some(std::env::temp_dir()),
            rules: ServerRules { cheats: true, starting_coins: Some(0), starting_station_cash: Some(1_000_000), coin_rate: 250, xp_rate: 1000 },
            ..Config::default()
        };
        assert_eq!(Config::parse(&public.text()).unwrap(), public);
        assert_eq!(Config::parse(&Config::default().text()).unwrap(), Config::default());
        assert!(public.bind().is_unspecified());
    }

    #[test]
    fn a_public_server_without_an_accounts_line_takes_invited_players_only() {
        assert!(Config::parse("access = public\naddress = 8.8.4.4").unwrap().invited_only);
        assert!(!Config::parse("access = friends\naddress = 10.0.0.5").unwrap().invited_only);
    }

    #[test]
    fn every_bad_value_is_refused() {
        for bad in [
            "name = ab",
            "name = \u{1b}[31mred",
            "name = <b>hello</b>",
            "name = two  spaces",
            "nonsense",
            "unknown = 1",
            "name = One Realm\nname = Two Realm",
            "access = yes",
            "access = public",
            "access = friends",
            "access = private\naddress = 10.0.0.5",
            "access = friends\naddress = 8.8.4.4",
            "access = friends\naddress = 0.0.0.0",
            "access = friends\naddress = 127.0.0.1",
            "access = public\naddress = 0.0.0.0",
            "access = public\naddress = 192.168.1.20",
            "access = public\naddress = 127.0.0.1",
            "access = public\naddress = 100.100.1.1",
            "access = public\naddress = example.org",
            "access = public\naddress = 8.8.4.4:20042",
            "accounts = everyone",
            "max_players = 0",
            "max_players = 1025",
            "max_players = -1",
            "new_accounts_per_address = 0",
            "new_accounts_per_address = 51",
            "game_port = 80",
            "game_port = 99999",
            "game_port = 20042",
            "programs = bin",
            "cheats = yes",
            "cheats = on\ncheats = off",
            "starting_coins = -1",
            "starting_coins = 1000001",
            "starting_station_cash = 99999999999",
            "coin_rate = 0",
            "xp_rate = 1001",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad:?}");
        }
    }
}
