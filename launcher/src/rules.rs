//! What a host says about a server's rules (cheats, start, rates): read from the lists, shown in the
//! Servers tab, and sent along when this launcher lists its own realm. The fields are those of
//! `servers/README.md`. They are the host's words: a changed server can say anything, so the launcher
//! shows them as that and never acts on them.
use serde_json::{Value, json};

const MAX_START: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub cheats: bool,
    pub cheats_used: bool,
    pub starting_coins: Option<u32>,
    pub starting_station_cash: Option<u32>,
    /// Percent of the usual game.
    pub coin_rate: u32,
    pub xp_rate: u32,
}

impl Rules {
    /// The usual game, as this launcher hosts it.
    pub fn usual(cheats_used: bool) -> Self {
        Self { cheats: false, cheats_used, starting_coins: Some(0), starting_station_cash: None, coin_rate: 100, xp_rate: 100 }
    }

    /// A stranger's `rules`, or `None` when they are missing or anything in them is off: half a label
    /// would mislead. Fields this launcher does not know are left for a newer one.
    pub fn read(value: &Value) -> Option<Self> {
        let number = |key: &str, least: u64, most: u64| {
            let n = value.get(key)?.as_u64().filter(|n| (least..=most).contains(n))?;
            u32::try_from(n).ok()
        };
        let start = |key: &str| match value.get(key) {
            None => Some(None),
            Some(_) => number(key, 0, MAX_START).map(Some),
        };
        let cheats = value.get("cheats")?.as_bool()?;
        Some(Self {
            cheats,
            cheats_used: value.get("cheats_used")?.as_bool()? || cheats,
            starting_coins: start("starting_coins")?,
            starting_station_cash: start("starting_station_cash")?,
            coin_rate: number("coin_rate", 100, 1000)?,
            xp_rate: number("xp_rate", 100, 1000)?,
        })
    }

    pub fn json(&self) -> Value {
        let mut value = json!({
            "cheats": self.cheats, "cheats_used": self.cheats_used, "coin_rate": self.coin_rate, "xp_rate": self.xp_rate,
        });
        for (key, amount) in [("starting_coins", self.starting_coins), ("starting_station_cash", self.starting_station_cash)] {
            if let Some(amount) = amount {
                value[key] = amount.into();
            }
        }
        value
    }

    /// The bytes the live list verifies (`directory.py` `rules_message`), apart from the announce so
    /// that a list which does not know rules still takes it.
    pub fn message(&self, identity: &str, time: u64) -> Vec<u8> {
        let mut lines = vec![
            "osfr-rules-v1".to_owned(),
            identity.to_owned(),
            time.to_string(),
            format!("cheats={}", u8::from(self.cheats)),
            format!("cheats_used={}", u8::from(self.cheats_used)),
        ];
        lines.extend(self.starting_coins.map(|n| format!("starting_coins={n}")));
        lines.extend(self.starting_station_cash.map(|n| format!("starting_station_cash={n}")));
        lines.push(format!("coin_rate={}", self.coin_rate));
        lines.push(format!("xp_rate={}", self.xp_rate));
        lines.join("\n").into_bytes()
    }

    /// One short line, made only of our own words and checked numbers.
    pub fn label(&self) -> String {
        let mut parts = vec![match (self.cheats, self.cheats_used) {
            (true, _) => "Cheats on".to_owned(),
            (_, true) => "Cheats have been used".to_owned(),
            _ => "No cheats".to_owned(),
        }];
        let start = [(self.starting_coins, "coins"), (self.starting_station_cash, "SC")];
        let gifts: Vec<_> = start.iter().filter_map(|(n, what)| n.filter(|n| *n > 0).map(|n| format!("{n} {what}"))).collect();
        if !gifts.is_empty() {
            parts.push(format!("Start with {}", gifts.join(" and ")));
        } else if self.starting_coins == Some(0) {
            parts.push("Fresh start".to_owned());
        }
        for (rate, what) in [(self.coin_rate, "coins"), (self.xp_rate, "XP")] {
            if rate != 100 {
                parts.push(format!("{}x {what}", f64::from(rate) / 100.0));
            }
        }
        parts.join(" \u{b7} ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said() -> Value {
        json!({"cheats": false, "cheats_used": true, "starting_coins": 500, "starting_station_cash": 0, "coin_rate": 100, "xp_rate": 250})
    }

    #[test]
    fn good_rules_read_back_and_are_told_in_words() {
        let rules = Rules::read(&said()).unwrap();
        assert_eq!(rules.json(), said());
        assert_eq!(rules.label(), "Cheats have been used \u{b7} Start with 500 coins \u{b7} 2.5x XP");
        assert_eq!(Rules::usual(false).label(), "No cheats \u{b7} Fresh start");
        assert_eq!(Rules::read(&Rules::usual(true).json()), Some(Rules::usual(true)));
        let mut newer = said();
        newer["something_new"] = json!("x");
        assert_eq!(Rules::read(&newer), Some(rules));
        // Cheats that are on have been used, whatever the host says about it.
        let mut odd = said();
        (odd["cheats"], odd["cheats_used"]) = (json!(true), json!(false));
        assert!(Rules::read(&odd).unwrap().cheats_used);
    }

    #[test]
    fn hostile_rules_are_dropped_whole() {
        for bad in [json!(null), json!([]), json!("x"), json!(1), json!({})] {
            assert_eq!(Rules::read(&bad), None, "{bad}");
        }
        for (key, value) in [
            ("cheats", json!("no")), ("cheats", json!(0)), ("cheats", json!(null)), ("cheats_used", json!([])),
            ("starting_coins", json!(-1)), ("starting_coins", json!(1_000_001)), ("starting_coins", json!(1.5)),
            ("starting_coins", json!(null)), ("starting_station_cash", json!(u64::MAX)), ("coin_rate", json!(0)),
            ("coin_rate", json!(4_294_967_396_u64)), ("xp_rate", json!("<b>200</b>")), ("xp_rate", json!(1001)),
        ] {
            let mut bad = said();
            bad[key] = value;
            assert_eq!(Rules::read(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_signed_bytes_match_the_directory() {
        // directory.py rules_message: the identity, the time, then key=value in its RULES order.
        assert_eq!(
            Rules::read(&said()).unwrap().message("ab", 1_700_000_000),
            b"osfr-rules-v1\nab\n1700000000\ncheats=0\ncheats_used=1\nstarting_coins=500\nstarting_station_cash=0\ncoin_rate=100\nxp_rate=250"
        );
    }
}
