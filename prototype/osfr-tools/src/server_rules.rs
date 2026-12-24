//! A host's own rules for one server: cheats, what a new character starts with, and the coin and
//! XP rates. `freerealms-server` keeps them in `server.conf` and passes them to the gateway as
//! arguments, so both read and check them here. The ranges are revival choices (R).
//!
//! Also the permanent mark of a world that ever ran with cheats on. It is a plain file on the
//! host's own computer: it keeps an honest host honest, and proves nothing about a changed server.
use crate::character_store::replace_bytes;
use crate::game_rules::RulePolicy;
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// (R) Far below the wallet and coin limits, so a start can never overflow them.
pub const MAX_START: u32 = 1_000_000;
/// (R) Percent of the game's own payouts: 100 is normal, 1000 is ten times as much.
pub const RATES: std::ops::RangeInclusive<u32> = 100..=1000;

/// The names in `server.conf`; the same words with `--` and dashes are the gateway's arguments.
pub const KEYS: [&str; 5] = ["cheats", "starting_coins", "starting_station_cash", "coin_rate", "xp_rate"];
pub const FLAGS: [&str; 5] = ["--cheats", "--starting-coins", "--starting-station-cash", "--coin-rate", "--xp-rate"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ServerRules {
    /// Players may use [`is_own_cheat`] on their own character. Off: staff only.
    pub cheats: bool,
    /// `None` is the game's own start: no coins, and the content's small Station Cash welcome.
    pub starting_coins: Option<u32>,
    pub starting_station_cash: Option<u32>,
    pub coin_rate: u32,
    pub xp_rate: u32,
}

impl Default for ServerRules {
    fn default() -> Self {
        Self { cheats: false, starting_coins: None, starting_station_cash: None, coin_rate: 100, xp_rate: 100 }
    }
}

impl ServerRules {
    /// Set one rule by its `server.conf` name; an empty value is the default. `false` when `key`
    /// is no rule.
    pub fn set(&mut self, key: &str, value: &str) -> Result<bool, String> {
        let usual = Self::default();
        let number = |range: std::ops::RangeInclusive<u32>| {
            let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            (value.parse().ok().filter(|n| digits && range.contains(n)))
                .ok_or(format!("{key} must be a whole number from {} to {}.", range.start(), range.end()))
        };
        match key {
            "cheats" => {
                self.cheats = match value {
                    "" | "off" => false,
                    "on" => true,
                    _ => return Err("cheats must be on or off.".into()),
                }
            }
            "starting_coins" if value.is_empty() => self.starting_coins = None,
            "starting_coins" => self.starting_coins = Some(number(0..=MAX_START)?),
            "starting_station_cash" if value.is_empty() => self.starting_station_cash = None,
            "starting_station_cash" => self.starting_station_cash = Some(number(0..=MAX_START)?),
            "coin_rate" if value.is_empty() => self.coin_rate = usual.coin_rate,
            "coin_rate" => self.coin_rate = number(RATES)?,
            "xp_rate" if value.is_empty() => self.xp_rate = usual.xp_rate,
            "xp_rate" => self.xp_rate = number(RATES)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The value of each of [`KEYS`], as [`Self::set`] reads it.
    pub fn values(&self) -> [String; 5] {
        let start = |amount: Option<u32>| amount.map(|n| n.to_string()).unwrap_or_default();
        [
            if self.cheats { "on" } else { "off" }.into(),
            start(self.starting_coins),
            start(self.starting_station_cash),
            self.coin_rate.to_string(),
            self.xp_rate.to_string(),
        ]
    }

    /// The gateway's arguments: only what differs from the usual game.
    pub fn arguments(&self) -> Vec<String> {
        let changed = FLAGS.iter().zip(self.values()).zip(Self::default().values());
        changed.filter(|((_, now), usual)| now != usual).flat_map(|((flag, now), _)| [(*flag).to_owned(), now]).collect()
    }

    /// The game policy that sessions carry.
    pub fn policy(&self) -> RulePolicy {
        RulePolicy { cheats: self.cheats, coin_rate: self.coin_rate, xp_rate: self.xp_rate, ..RulePolicy::default() }
    }

    /// The `rules` of an entry in the public server list (`servers/schema/server.schema.json`).
    pub fn listing(&self, cheats_used: bool) -> Value {
        let mut rules = json!({
            "cheats": self.cheats,
            "cheats_used": cheats_used || self.cheats,
            "starting_coins": self.starting_coins.unwrap_or(0),
            "coin_rate": self.coin_rate,
            "xp_rate": self.xp_rate,
        });
        if let Some(amount) = self.starting_station_cash {
            rules["starting_station_cash"] = amount.into();
        }
        rules
    }
}

impl std::fmt::Display for ServerRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let start = |amount: Option<u32>| amount.map_or("the game's own".to_owned(), |n| n.to_string());
        write!(
            f,
            "cheats {}, starting coins {}, starting Station Cash {}, coins {}%, XP {}%",
            if self.cheats { "on" } else { "off" },
            start(self.starting_coins),
            start(self.starting_station_cash),
            self.coin_rate,
            self.xp_rate,
        )
    }
}

/// What a player may use where the host turned cheats on, always on their own character: level,
/// coins, items by number, and moving within the zone. Exact shapes, so a word added to the
/// developer commands, or a form that names another player, is never open to players by accident.
pub fn is_own_cheat(command: &str) -> bool {
    let number = |word: &str| word.parse::<u32>().is_ok();
    match command.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["level" | "coins", n] => number(n),
        ["give", item] => number(item),
        ["give", item, count] => number(item) && number(count),
        // Marks are the builders' own notes.
        ["goto", "mark", _, ..] => false,
        ["goto", _, ..] => true,
        _ => false,
    }
}

pub const OWN_CHEATS_HELP: &str = "This server allows these on your own character: realm level N, realm coins N, \
     realm give ITEM-NUMBER [COUNT], realm goto PLACE.";

/// Beside the gateway's `--state` file.
pub fn marker(state_dir: &Path) -> PathBuf {
    state_dir.join("cheats-used.json")
}

/// Whether this world ever ran with cheats on. A marker that cannot be read still counts.
pub fn cheats_used(state_dir: &Path) -> bool {
    marker(state_dir).symlink_metadata().is_ok()
}

/// Write the mark once; it is never taken away.
pub fn remember_cheats(state_dir: &Path) -> io::Result<()> {
    if cheats_used(state_dir) {
        return Ok(());
    }
    std::fs::create_dir_all(state_dir)?;
    let since = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    replace_bytes(&marker(state_dir), json!({"version": 1, "since": since}).to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_back_and_bad_ones_are_refused() {
        let mut rules = ServerRules::default();
        assert!(rules.arguments().is_empty());
        for (key, value) in KEYS.iter().zip(["on", "500", "0", "150", "1000"]) {
            assert!(rules.set(key, value).unwrap());
        }
        let mut again = ServerRules::default();
        for (key, value) in KEYS.iter().zip(rules.values()) {
            again.set(key, &value).unwrap();
        }
        assert_eq!(again, rules);
        assert_eq!(rules.arguments()[..2], ["--cheats", "on"]);
        assert_eq!(rules.arguments().len(), 10);
        for key in KEYS {
            again.set(key, "").unwrap();
        }
        assert_eq!(again, ServerRules::default());
        assert!(!again.set("name", "x").unwrap());
        for (key, value) in [
            ("cheats", "yes"), ("cheats", "1"), ("starting_coins", "-1"), ("starting_coins", "+1"), ("starting_coins", "1000001"),
            ("starting_coins", "4294967296"), ("starting_station_cash", "1e6"), ("starting_station_cash", "99999999999999999999"),
            ("coin_rate", "99"), ("coin_rate", "0"), ("xp_rate", "1001"), ("xp_rate", "2x"),
        ] {
            assert!(again.set(key, value).is_err(), "{key} = {value}");
        }
        assert_eq!(again, ServerRules::default(), "a refused value changes nothing");
    }

    #[test]
    fn only_the_listed_shapes_are_a_players_cheats() {
        for yes in ["level 20", "coins 500", "give 5", "give 5 2", "goto queen valerian", "goto 1 2", "goto 1 2 3"] {
            assert!(is_own_cheat(yes), "{yes}");
        }
        for no in [
            "", "level", "coins", "give", "goto", "coins -5", "level 1 2", "coins pip player 500", "give pip player 5", "give pip 5",
            "give 5 2 pip", "goto mark base", "take pip player 5 all", "sc 500", "god", "win", "ban pip", "kick pip", "role 2 admin",
            "send pip 1 2 3", "bring pip", "freeze pip", "season on winter", "broadcast hi", "reload all", "place 5", "code new",
        ] {
            assert!(!is_own_cheat(no), "{no}");
        }
    }

    #[test]
    fn the_mark_stays_and_a_listing_admits_it() {
        let dir = std::env::temp_dir().join(format!("osfr-cheats-mark-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!cheats_used(&dir));
        remember_cheats(&dir).unwrap();
        let first = std::fs::read(marker(&dir)).unwrap();
        remember_cheats(&dir).unwrap();
        assert!(cheats_used(&dir) && std::fs::read(marker(&dir)).unwrap() == first);
        std::fs::write(marker(&dir), "broken").unwrap();
        assert!(cheats_used(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        let off = ServerRules::default().listing(true);
        assert_eq!((&off["cheats"], &off["cheats_used"]), (&json!(false), &json!(true)));
        assert!(off.get("starting_station_cash").is_none());
        let on = ServerRules { cheats: true, ..Default::default() };
        assert_eq!(on.listing(false)["cheats_used"], true);
    }
}
