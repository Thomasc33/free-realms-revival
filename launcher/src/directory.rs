//! Server browser: the realm directory (launcher repo `directory/`). Hosts announce a listed realm about
//! once a minute, signed by the realm's listing key; everyone reads the list. The directory checks each
//! realm through its login broker (AUTH2 type 3, server v0.1.5+) before listing it.
//!
//! A second list lives in this project's repository (`servers/`, docs/Distribution.md) and is published
//! with the website. Both are written by strangers: every row is checked again here.

use crate::Result;
use crate::patch::{Url, fetch_bytes, post_json};
use crate::rules::Rules;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

/// The directory this launcher uses unless launcher.json names another (`directory_url`).
pub const DIRECTORY_URL: &str = "https://osfr-directory-719499959539.us-central1.run.app";

/// The community list from this project's repository.
pub const LIST_URL: &str = "https://thomasc33.github.io/free-realms-revival/servers.json";
/// Where a host adds a server to it.
pub const ADD_URL: &str =
    "https://github.com/Thomasc33/free-realms-revival/issues/new?template=add-server.yml";
/// The terms for using either list, and the version a host accepts here (`scripts/servers.py` `TERMS`).
pub const TERMS_URL: &str =
    "https://github.com/Thomasc33/free-realms-revival/blob/main/docs/Server-operator-terms.md";
pub const TERMS: &str = "2026-12-23";
/// More rows than this from one list are ignored.
const MAX_ROWS: usize = 500;
/// The community list is checked every half hour; an older "online" says nothing any more.
const FRESH_SECONDS: u64 = 3 * 3600;

/// One listed realm.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub name: String,
    pub description: String,
    /// The realm's login address (`ip:20042`), as Join takes it.
    pub address: String,
    pub broker: String,
    /// The realm's server identity (hex), proven to the list by the realm itself.
    pub identity: String,
    /// Community list only: the GitHub user who listed it, the key that proves its identity (hex),
    /// and its region.
    pub owner: String,
    pub listing_key: String,
    pub region: String,
    /// Whether it answered the list's last check; `None` when that is not known.
    pub online: Option<bool>,
    /// Offline for two weeks or more.
    pub stale: bool,
    /// What the host says about cheats, the start and rates; `None` when nothing valid was said.
    pub rules: Option<Rules>,
}

/// Both lists together, and what went wrong with either.
#[derive(Debug, Default)]
pub struct Listings {
    pub servers: Vec<Listing>,
    pub problems: Vec<String>,
}

/// What a host announces; the directory checks it against the realm's broker.
pub struct Announce<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub address: &'a str,
    pub broker: &'a str,
    pub identity: &'a str,
    pub rules: Rules,
}

/// Both lists, fetched side by side; one that fails does not hide the other.
pub fn all_servers(base: &str) -> Listings {
    let (live, listed) = std::thread::scope(|scope| {
        let live = scope.spawn(|| servers(base));
        let listed = community_servers(LIST_URL);
        let failed = || Err("The server list could not be read.".to_owned());
        (live.join().unwrap_or_else(|_| failed()), listed)
    });
    combine(live, listed)
}

fn combine(live: Result<Vec<Listing>>, listed: Result<Vec<Listing>>) -> Listings {
    let mut problems = Vec::new();
    let mut take = |name: &str, result: Result<Vec<Listing>>| {
        result.unwrap_or_else(|_| {
            problems.push(format!("The {name} list cannot be reached right now."));
            Vec::new()
        })
    };
    let (live, listed) = (take("live", live), take("community", listed));
    Listings {
        servers: merge(live, listed),
        problems,
    }
}

/// One row per server identity. The community row wins: its address was read by a person and comes with
/// the key that proves the identity. A live row at that same address shows that the server is up; one at
/// another address may be a copycat (an identity is no secret) and is dropped.
fn merge(live: Vec<Listing>, listed: Vec<Listing>) -> Vec<Listing> {
    let mut rows: Vec<Listing> = Vec::new();
    for row in listed.into_iter().chain(live) {
        match rows.iter_mut().find(|r| r.identity == row.identity) {
            Some(known) => {
                if known.broker == row.broker && row.online == Some(true) {
                    known.online = Some(true);
                    known.stale = false;
                    // The live words are newer, but a cheats mark on either list stays.
                    let used = known.rules.is_some_and(|r| r.cheats_used);
                    if let Some(mut rules) = row.rules {
                        rules.cheats_used |= used;
                        known.rules = Some(rules);
                    }
                }
            }
            None => rows.push(row),
        }
    }
    rows
}

/// The realms that announce themselves, from the directory at `base`.
pub fn servers(base: &str) -> Result<Vec<Listing>> {
    let url = Url::parse(&format!("{}/v1/servers", base.trim_end_matches('/')))?;
    parse_live(&fetch_bytes(&url, 1 << 20, &AtomicBool::new(false))?)
}

fn community_servers(url: &str) -> Result<Vec<Listing>> {
    let body = fetch_bytes(&Url::parse(url)?, 4 << 20, &AtomicBool::new(false))?;
    parse_community(&body, now())
}

fn parse_live(body: &[u8]) -> Result<Vec<Listing>> {
    let live = |row: &serde_json::Value| {
        Some(Listing {
            // It announced itself in the last three minutes.
            online: Some(true),
            ..listing(row)?
        })
    };
    Ok(rows(&document(body)?)?.iter().take(MAX_ROWS).filter_map(live).collect())
}

fn parse_community(body: &[u8], now: u64) -> Result<Vec<Listing>> {
    let value = document(body)?;
    if value["version"].as_u64() != Some(1) {
        return Err("The community list needs a newer launcher.".into());
    }
    let fresh = value["generated"]
        .as_str()
        .and_then(unix_time)
        .is_some_and(|made| now.saturating_sub(made) <= FRESH_SECONDS);
    let listed = |row: &serde_json::Value| {
        let text = |key: &str| row[key].as_str().unwrap_or("");
        let (owner, key, region) = (text("owner"), text("listing_key"), text("region"));
        if !github_login(owner) || !hex64(key) {
            return None;
        }
        let known = ["NA", "EU", "AS", "OC", "SA", "AF"].contains(&region);
        Some(Listing {
            owner: owner.to_owned(),
            listing_key: key.to_owned(),
            region: if known { region.to_owned() } else { String::new() },
            online: row["online"].as_bool().filter(|_| fresh),
            stale: row["stale"].as_bool().unwrap_or(false),
            ..listing(row)?
        })
    };
    Ok(rows(&value)?.iter().take(MAX_ROWS).filter_map(listed).collect())
}

fn document(body: &[u8]) -> Result<serde_json::Value> {
    serde_json::from_slice(body).map_err(|_| "The server list is unreadable.".to_owned())
}

fn rows(value: &serde_json::Value) -> Result<&Vec<serde_json::Value>> {
    value["servers"]
        .as_array()
        .ok_or_else(|| "The server list is unreadable.".to_owned())
}

/// The part both lists share, or `None` for a row that breaks the rules.
fn listing(row: &serde_json::Value) -> Option<Listing> {
    let text = |key: &str| row[key].as_str();
    let (address, broker) = (endpoint(text("address")?)?, endpoint(text("broker")?)?);
    let identity = text("identity")?;
    let name = clean(text("name")?, 32);
    if address.ip() != broker.ip() || !hex64(identity) || name.is_empty() {
        return None;
    }
    Some(Listing {
        name,
        description: clean(text("description").unwrap_or(""), 100),
        address: address.to_string(),
        broker: broker.to_string(),
        identity: identity.to_owned(),
        rules: Rules::read(&row["rules"]),
        ..Default::default()
    })
}

/// A stranger's text as we show it: plain ASCII on one line. Both lists allow nothing else, so control
/// characters, right-to-left overrides and look-alike letters have no business here.
fn clean(text: &str, limit: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let words: Vec<_> = plain.split(' ').filter(|w| !w.is_empty()).collect();
    words.join(" ").chars().take(limit).collect()
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn github_login(text: &str) -> bool {
    (1..=39).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !text.starts_with('-')
}

/// `ip:port` on the public internet: a list must never point a player at their own home network.
fn endpoint(text: &str) -> Option<SocketAddr> {
    let address: SocketAddr = text.parse().ok()?;
    (address.port() >= 1024 && public_ip(address.ip())).then_some(address)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b & 0xfe) == 18)
                || (a == 192 && b == 0 && c == 0))
        }
        IpAddr::V6(v6) => {
            // Global unicast only, without the ranges that wrap an IPv4 address or are for documentation.
            let [a, b, ..] = v6.segments();
            (a & 0xe000) == 0x2000 && a != 0x2002 && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

/// Seconds since 1970 of `2026-12-21T12:00:00Z`, the one form the community list writes.
fn unix_time(text: &str) -> Option<u64> {
    let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<u64>().ok();
    let shape = text.len() == 20 && text.ends_with('Z');
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    if !shape || year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from the civil calendar, counting years from March.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?)
}

/// Ask a listed server to prove its identity: its broker signs a fresh number with the listing key
/// (AUTH2 type 3). The identity alone is public, so a copycat could show it.
pub fn prove(broker: &str, identity: &[u8; 32], listing_key: &str) -> Result<()> {
    let refused = || "This server could not prove that it is the one on the list, so the launcher did not connect. It may be switched off, or someone else may be using its address.".to_owned();
    let address: SocketAddr = broker.trim().parse().map_err(|_| refused())?;
    let key: Vec<u8> = (0..listing_key.len())
        .step_by(2)
        .map_while(|i| u8::from_str_radix(listing_key.get(i..i + 2)?, 16).ok())
        .collect();
    let key = <[u8; 32]>::try_from(key)
        .ok()
        .and_then(|key| VerifyingKey::from_bytes(&key).ok())
        .ok_or_else(refused)?;
    let mut nonce = [0; 32];
    getrandom::getrandom(&mut nonce).map_err(|_| "This computer gave no random numbers.".to_owned())?;
    let request = [b"AUTH2\x03".as_slice(), &nonce].concat();
    let reply = crate::auth::exchange(address, &request).map_err(|_| refused())?;
    let proof = Signature::from_slice(&reply[1..65]).map_err(|_| refused())?;
    let message = [b"osfr-listing-v1".as_slice(), identity, &nonce].concat();
    key.verify_strict(&message, &proof).map_err(|_| refused())
}

/// The lines a host pastes into the "Add my server" form (`scripts/servers.py` reads them).
pub fn form_details(address: &str, broker: &str, identity: &str, key: &SigningKey, rules: &Rules) -> String {
    let key = hex(key.verifying_key().as_bytes());
    format!("address: {address}\nbroker: {broker}\nidentity: {identity}\nlisting_key: {key}\nrules: {}\n", rules.json())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes the directory verifies (`directory.py` `announce_message`).
fn announce_message(a: &Announce, key_hex: &str, time: u64) -> Vec<u8> {
    let fields = [
        a.name,
        a.description,
        a.address,
        a.broker,
        a.identity,
        key_hex,
    ];
    let mut text = fields.join("\n");
    text.push_str(&format!("\n{time}"));
    [b"osfr-announce-v1\n".as_slice(), text.as_bytes()].concat()
}

/// List (or keep listed) a realm; the directory's error message on refusal.
pub fn announce(base: &str, key: &SigningKey, a: &Announce) -> Result<()> {
    let key_hex = hex(key.verifying_key().as_bytes());
    let time = now();
    let sig = hex(&key.sign(&announce_message(a, &key_hex, time)).to_bytes());
    let rules_sig = hex(&key.sign(&a.rules.message(a.identity, time)).to_bytes());
    let body = serde_json::json!({
        "name": a.name, "description": a.description, "address": a.address, "broker": a.broker,
        "identity": a.identity, "listing_key": key_hex, "time": time, "sig": sig,
        "rules": a.rules.json(), "rules_sig": rules_sig,
    });
    send(base, "/v1/announce", &body)
}

/// Take a realm off the list (when hosting stops).
pub fn delist(base: &str, key: &SigningKey, identity: &str) -> Result<()> {
    let time = now();
    let message = format!("osfr-delist-v1\n{identity}\n{time}");
    let sig = hex(&key.sign(message.as_bytes()).to_bytes());
    send(
        base,
        "/v1/delist",
        &serde_json::json!({"identity": identity, "time": time, "sig": sig}),
    )
}

fn send(base: &str, path: &str, body: &serde_json::Value) -> Result<()> {
    let url = Url::parse(&format!("{}{path}", base.trim_end_matches('/')))?;
    let (status, reply) = post_json(&url, body.to_string().as_bytes())?;
    if status == 200 {
        return Ok(());
    }
    let error = serde_json::from_slice::<serde_json::Value>(&reply)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned));
    Err(error.unwrap_or_else(|| format!("The server list answered HTTP {status}.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `scripts/address.py` changes them together.
    #[test]
    fn every_address_is_the_one_in_address_json() {
        let now: serde_json::Value =
            serde_json::from_str(include_str!("../../address.json")).unwrap();
        let (site, repo) = (now["website"].as_str().unwrap(), now["repository"].as_str().unwrap());
        assert_eq!(LIST_URL, format!("{site}/servers.json"));
        assert_eq!(crate::release::REPO, repo);
        assert!(ADD_URL.starts_with(&format!("https://github.com/{repo}/issues/")));
    }

    #[test]
    fn the_signed_announce_matches_the_directory_format() {
        // directory.py: b"osfr-announce-v1\n" + "\n".join([name, description, address, broker,
        // identity, listing_key, str(time)]).
        let a = Announce {
            name: "Housing Party",
            description: "Come decorate",
            address: "203.0.113.7:20042",
            broker: "203.0.113.7:20043",
            identity: "ab",
            rules: Rules::usual(false),
        };
        assert_eq!(
            announce_message(&a, "cd", 1700000000),
            b"osfr-announce-v1\nHousing Party\nCome decorate\n203.0.113.7:20042\n203.0.113.7:20043\nab\ncd\n1700000000"
        );
    }

    fn row(n: u8) -> serde_json::Value {
        serde_json::json!({
            "slug": "party", "name": "Housing Party", "description": "Come decorate",
            "address": format!("8.8.4.{n}:20042"), "broker": format!("8.8.4.{n}:20043"),
            "identity": format!("{n:02x}").repeat(32), "listing_key": "ab".repeat(32),
            "owner": "some-host", "region": "EU", "online": true, "stale": false,
        })
    }

    fn list(rows: &[serde_json::Value]) -> Vec<u8> {
        serde_json::json!({"version": 1, "generated": "2026-12-21T12:00:00Z", "servers": rows})
            .to_string()
            .into_bytes()
    }

    const MADE: u64 = 1_797_854_400; // 2026-12-21T12:00:00Z

    #[test]
    fn published_times_are_read_and_an_old_list_claims_nothing_about_who_is_online() {
        assert_eq!(unix_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_time("2000-02-29T00:00:01Z"), Some(951_782_401));
        assert_eq!(unix_time("2026-12-21T12:00:00Z"), Some(MADE));
        for bad in ["", "2026-12-21", "2026-13-21T12:00:00Z", "2026-12-21T12:00:00+1", "é026-12-21T12:00:0Z"] {
            assert_eq!(unix_time(bad), None, "{bad}");
        }
        let body = list(&[row(1)]);
        assert_eq!(parse_community(&body, MADE + 60).unwrap()[0].online, Some(true));
        assert_eq!(parse_community(&body, MADE + 86_400).unwrap()[0].online, None);
    }

    #[test]
    fn text_from_strangers_is_plain_short_and_on_one_line() {
        assert_eq!(clean("  Par\u{202e}ty\n\u{200b}\tnight\0 ", 32), "Party night");
        assert_eq!(clean("P\u{430}rty \u{1f600}", 32), "Prty");
        assert_eq!(clean(&"x".repeat(500), 32).len(), 32);
    }

    #[test]
    fn rows_that_break_the_rules_are_left_out_and_good_ones_stay() {
        let mut rows = vec![row(1), serde_json::json!(null), serde_json::json!("x")];
        for (key, value) in [
            ("identity", serde_json::json!("AB".repeat(32))),
            ("identity", serde_json::json!(7)),
            ("name", serde_json::json!("\u{202e}\u{200b}")),
            ("owner", serde_json::json!("not a login")),
            ("listing_key", serde_json::json!("")),
            ("broker", serde_json::json!("8.8.4.9:20043")),
            ("broker", serde_json::json!("8.8.4.2:22")),
            ("address", serde_json::json!("play.example.org:20042")),
        ] {
            let mut bad = row(2);
            bad[key] = value;
            rows.push(bad);
        }
        for ip in [
            "127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0",
            "224.0.0.1", "255.255.255.255", "203.0.113.7", "198.18.0.1", "[::1]", "[fe80::1]", "[fc00::1]",
            "[ff0e::1]", "[::ffff:127.0.0.1]", "[64:ff9b::7f00:1]", "[2002:7f00:1::]", "[2001::1]", "[2001:db8::1]",
        ] {
            let mut bad = row(2);
            bad["address"] = serde_json::json!(format!("{ip}:20042"));
            bad["broker"] = serde_json::json!(format!("{ip}:20043"));
            rows.push(bad);
        }
        let read = parse_community(&list(&rows), MADE).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].owner.as_str(), read[0].region.as_str()), ("some-host", "EU"));
        assert!(public_ip("2606:4700::1111".parse().unwrap()));
        assert!(parse_community(b"[]", MADE).is_err());
        assert!(parse_community(br#"{"version":2,"servers":[]}"#, MADE).is_err());
        assert!(parse_live(b"<html>").is_err());
        assert_eq!(parse_live(&list(&vec![row(3); 2000])).unwrap().len(), MAX_ROWS);
    }

    #[test]
    fn rules_are_optional_and_bad_ones_never_hide_a_server() {
        let said = serde_json::json!({"cheats": false, "cheats_used": false, "starting_coins": 500, "coin_rate": 100, "xp_rate": 200});
        let with = |n: u8, rules: serde_json::Value| {
            let mut row = row(n);
            row["rules"] = rules;
            row
        };
        let rows = [row(1), with(2, said.clone()), with(3, serde_json::json!({"cheats": "<b>"}))];
        for read in [parse_live(&list(&rows)).unwrap(), parse_community(&list(&rows), MADE).unwrap()] {
            assert_eq!(read.len(), 3);
            assert_eq!(read.iter().map(|r| r.rules.is_some()).collect::<Vec<_>>(), [false, true, false]);
        }
        // The live list is newer, but it does not wash off a mark on the community list.
        let mut marked = said.clone();
        marked["cheats_used"] = true.into();
        let listed = parse_community(&list(&[with(2, marked)]), MADE).unwrap();
        let mut newer = said;
        newer["starting_coins"] = 0.into();
        let merged = merge(parse_live(&list(&[with(2, newer)])).unwrap(), listed);
        let rules = merged[0].rules.unwrap();
        assert!(rules.cheats_used && rules.starting_coins == Some(0));
    }

    #[test]
    fn one_failing_list_does_not_hide_the_other() {
        let good = || parse_live(&list(&[row(1)]));
        let bad = || Err("offline".to_owned());
        assert!(combine(good(), good()).problems.is_empty());
        for (live, listed, name) in [(good(), bad(), "community"), (bad(), good(), "live")] {
            let both = combine(live, listed);
            assert_eq!(both.servers.len(), 1);
            assert_eq!(both.problems.len(), 1);
            assert!(both.problems[0].contains(name));
        }
        assert_eq!(combine(bad(), bad()).problems.len(), 2);
    }

    #[test]
    fn the_lists_merge_by_identity_and_a_copied_identity_does_not_move_a_server() {
        let mut offline = row(1);
        offline["online"] = serde_json::json!(false);
        offline["stale"] = serde_json::json!(true);
        let listed = || parse_community(&list(&[offline.clone(), row(2)]), MADE).unwrap();
        let merged = merge(parse_live(&list(&[row(1), row(3)])).unwrap(), listed());
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].owner, "some-host");
        assert_eq!((merged[0].online, merged[0].stale), (Some(true), false));
        assert!(merged[2].owner.is_empty());
        let mut copycat = row(9);
        copycat["identity"] = row(1)["identity"].clone();
        let merged = merge(parse_live(&list(&[copycat])).unwrap(), listed());
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].address, "8.8.4.1:20042");
        assert_eq!((merged[0].online, merged[0].stale), (Some(false), true));
    }

    #[test]
    fn a_listed_server_must_sign_with_its_listing_key() {
        use std::io::{Read, Write};
        let ask = |seed: u8, served: [u8; 32]| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let broker = listener.local_addr().unwrap().to_string();
            let server = std::thread::spawn(move || {
                let (mut peer, _) = listener.accept().unwrap();
                let mut request = [0; 42];
                peer.read_exact(&mut request).unwrap();
                assert_eq!(&request[..10], b"\x26\0\0\0AUTH2\x03");
                let message = [b"osfr-listing-v1".as_slice(), &served, &request[10..]].concat();
                let proof = SigningKey::from_bytes(&[seed; 32]).sign(&message).to_bytes();
                peer.write_all(&[&[1][..], &proof, &[0; 4]].concat()).unwrap();
            });
            let key = hex(SigningKey::from_bytes(&[5; 32]).verifying_key().as_bytes());
            let result = prove(&broker, &[7; 32], &key);
            server.join().unwrap();
            result
        };
        assert_eq!(ask(5, [7; 32]), Ok(()));
        assert!(ask(6, [7; 32]).is_err(), "another key");
        assert!(ask(5, [8; 32]).is_err(), "another identity");
        assert!(prove("127.0.0.1:1", &[7; 32], "zz").is_err());
    }

    #[test]
    #[ignore = "live directory"]
    fn live_directory_lists_and_refuses_a_realm_it_cannot_reach() {
        assert!(servers(DIRECTORY_URL).is_ok());
        let key = SigningKey::from_bytes(&[5; 32]);
        let a = Announce {
            name: "Unreachable Test",
            description: "",
            address: "1.1.1.1:20042",
            broker: "1.1.1.1:20043",
            identity: &"ab".repeat(32),
            rules: Rules::usual(false),
        };
        let refused = announce(DIRECTORY_URL, &key, &a).unwrap_err();
        assert!(refused.contains("did not answer"), "{refused}");
    }
}
