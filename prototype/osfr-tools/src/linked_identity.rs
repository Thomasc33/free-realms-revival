//! (R) The optional shared ID (`identity/DESIGN.md`): checks the issuer's signed statement in an AUTH2 login and keeps
//! which account it belongs to. It never logs anybody in: the player's own key for this server still does that, so
//! neither the issuer nor whoever steals a Google account can open an account here.
//!
//! Every byte of a statement is hostile. The issuer's public keys and the policy are the operator's.
use crate::{character_store, trace};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

/// Version 1, key ID 8, player ID 16, issued 8, expires 8, signature 64 (`identity/assertion.js`).
pub const STATEMENT_BYTES: usize = 105;
const SIGNED_BYTES: usize = STATEMENT_BYTES - 64;
/// Ed25519 and this layout. There is no other algorithm to choose.
const VERSION: u8 = 1;
const DOMAIN: &[u8] = b"osfr-linked-id-v1";
/// (R) Home servers' clocks are often minutes off. The login nonce, not the time, is what stops a replay.
const SKEW: u64 = 300;
const MAX_LIFETIME: u64 = 600;
/// (R) With `require`, a linked player still gets in this long while the issuer cannot be reached.
const GRACE: u64 = 7 * 24 * 3600;
/// Not every login writes the file again.
const REFRESH: u64 = 3600;
const MAX_KEYS: usize = 4;
/// About 100 bytes a player, and a host may allow any number of accounts: a file we wrote must never stop a start.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Never asks for a shared ID and never looks at one.
    #[default]
    Ignore,
    /// Notes the shared ID of players who have one; everybody else plays as before.
    Accept,
    /// Only players with a shared ID, and one account for each. Admins are exempt: the operator named them.
    Require,
}

impl Policy {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "ignore" => Some(Self::Ignore),
            "accept" => Some(Self::Accept),
            "require" => Some(Self::Require),
            _ => None,
        }
    }

    /// What the broker answers a launcher that asks (AUTH2 type 6); nothing for `Ignore`.
    pub fn wire(self) -> Option<u8> {
        match self {
            Self::Ignore => None,
            Self::Accept => Some(1),
            Self::Require => Some(2),
        }
    }
}

/// The issuer's number for a player on this server only.
pub type PlayerId = [u8; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Malformed,
    UnknownVersion,
    UnknownKey,
    WrongSignature,
    Expired,
    /// This account has another shared ID, or this shared ID has another account.
    OtherAccount,
    Missing,
}

/// The login a statement must have been made for.
pub struct Login<'a> {
    pub server_id: &'a [u8; 32],
    pub public_key: &'a [u8],
    pub nonce: &'a [u8],
}

#[derive(Clone, Debug, Default)]
pub struct IssuerKeys(BTreeMap<[u8; 8], VerifyingKey>);

impl IssuerKeys {
    /// One public key of 64 hex digits a line, at most four; blank lines and `#` comments are skipped.
    pub fn parse(text: &str) -> io::Result<Self> {
        let mut keys = BTreeMap::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let key = unhex::<32>(line)
                .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
                .filter(|key| !key.is_weak())
                .ok_or_else(|| bad("an issuer key must be 64 hex digits"))?;
            let digest = Sha256::digest(key.as_bytes());
            let mut id = [0; 8];
            id.copy_from_slice(&digest[..8]);
            keys.insert(id, key);
        }
        if keys.is_empty() || keys.len() > MAX_KEYS {
            return Err(bad("the issuer key file needs one to four keys"));
        }
        Ok(Self(keys))
    }

    /// The player's ID, when the statement is the issuer's and was made for exactly this login.
    pub fn verify(&self, statement: &[u8], login: &Login, now: u64) -> Result<PlayerId, Refusal> {
        let statement: &[u8; STATEMENT_BYTES] = statement.try_into().map_err(|_| Refusal::Malformed)?;
        let (signed, signature) = statement.split_at(SIGNED_BYTES);
        if signed[0] != VERSION {
            return Err(Refusal::UnknownVersion);
        }
        let key = self.0.get(&signed[1..9]).ok_or(Refusal::UnknownKey)?;
        let signature = Signature::from_slice(signature).map_err(|_| Refusal::Malformed)?;
        // What this server knows, not what the statement says: one made for another server, key or login fails here.
        if login.public_key.len() != 32 || login.nonce.len() != 32 {
            return Err(Refusal::Malformed);
        }
        let message = [DOMAIN, signed, login.server_id, login.public_key, login.nonce].concat();
        key.verify_strict(&message, &signature).map_err(|_| Refusal::WrongSignature)?;
        let time = |at| crate::le::u64(signed, at).ok_or(Refusal::Malformed);
        let (issued, expires) = (time(25)?, time(33)?);
        let lifetime = expires.checked_sub(issued).ok_or(Refusal::Malformed)?;
        if lifetime > MAX_LIFETIME || issued > now.saturating_add(SKEW) || expires.saturating_add(SKEW) <= now {
            return Err(Refusal::Expired);
        }
        let mut player = [0; 16];
        player.copy_from_slice(&signed[9..25]);
        Ok(player)
    }
}

/// What `record` did for a player who may come in.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    New,
    Known,
    /// Linked before; only the time of this visit could not be written. The next login tries again.
    KnownUnsaved(io::ErrorKind),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    account: u64,
    /// When the issuer last vouched for this player, in Unix seconds.
    seen: u64,
}

impl Link {
    /// Vouched for less than `limit` seconds ago. A time in the future comes from a clock that was once set ahead and
    /// counts for nothing, but for the error every clock is allowed.
    fn within(&self, limit: u64, now: u64) -> bool {
        self.seen <= now.saturating_add(SKEW) && now.saturating_sub(self.seen) < limit
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Links {
    version: u32,
    /// By player ID in hex.
    links: BTreeMap<String, Link>,
}

/// The policy, the pinned keys and the links of one server.
#[derive(Default)]
pub struct LinkedIdentities {
    policy: Policy,
    keys: IssuerKeys,
    path: PathBuf,
    links: Links,
}

impl LinkedIdentities {
    /// `keys` is the operator's key file; `path` is where the links are kept. `Ignore` reads neither.
    pub fn open(policy: Policy, keys: Option<&Path>, path: PathBuf) -> io::Result<Self> {
        if policy == Policy::Ignore {
            return Ok(Self::default());
        }
        let keys = keys.ok_or_else(|| bad("a shared ID needs --shared-id-keys"))?;
        let keys = IssuerKeys::parse(&fs::read_to_string(keys)?)?;
        let links = match fs::metadata(&path) {
            Ok(file) if file.len() > MAX_FILE_BYTES => return Err(bad("the shared ID file is too large")),
            Ok(_) => serde_json::from_slice(&fs::read(&path)?)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Links { version: 1, ..Links::default() },
            Err(error) => return Err(error),
        };
        let accounts: BTreeSet<u64> = links.links.values().map(|link| link.account).collect();
        if links.version != 1
            || accounts.len() != links.links.len()
            || links.links.keys().any(|id| unhex::<16>(id).is_none())
        {
            return Err(bad("the shared ID file is damaged"));
        }
        Ok(Self { policy, keys, path, links })
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Before the login: whether it may go on, and with which shared ID. `account` is the one the handle has already;
    /// `exempt` is for admins. Nothing changes here, because the login is not proven yet.
    pub fn check(
        &self,
        statement: Option<&[u8]>,
        login: &Login,
        account: Option<u64>,
        exempt: bool,
        now: u64,
    ) -> Result<Option<PlayerId>, Refusal> {
        if self.policy == Policy::Ignore {
            return Ok(None);
        }
        let player = match statement {
            Some(statement) => self.keys.verify(statement, login, now).and_then(|player| {
                if self.conflicts(&player, account) { Err(Refusal::OtherAccount) } else { Ok(Some(player)) }
            }),
            None => Ok(None),
        };
        if self.policy == Policy::Accept || exempt {
            // The player's own key is enough here; a bad statement only means "no shared ID".
            return Ok(player.unwrap_or(None));
        }
        match player? {
            Some(player) => Ok(Some(player)),
            None if account.is_some_and(|account| self.vouched_lately(account, now)) => Ok(None),
            None => Err(Refusal::Missing),
        }
    }

    /// After a proven login. An error means that a new link was not kept; a player linked before is never refused
    /// because of a full or read-only disk.
    pub fn record(&mut self, player: &PlayerId, account: u64, now: u64) -> io::Result<Recorded> {
        if self.conflicts(player, Some(account)) {
            return Err(bad("the shared ID belongs to another account"));
        }
        let id = hex(player);
        let before = self.links.links.get(&id).cloned();
        if before.as_ref().is_some_and(|link| link.within(REFRESH, now)) {
            return Ok(Recorded::Known);
        }
        self.links.links.insert(id.clone(), Link { account, seen: now });
        let saved = serde_json::to_vec_pretty(&self.links)
            .map_err(io::Error::from)
            .and_then(|bytes| character_store::replace_bytes(&self.path, &bytes));
        if let Err(error) = saved {
            // Memory and file stay the same.
            return match before {
                Some(link) => {
                    self.links.links.insert(id, link);
                    Ok(Recorded::KnownUnsaved(error.kind()))
                }
                None => {
                    self.links.links.remove(&id);
                    Err(error)
                }
            };
        }
        Ok(if before.is_none() { Recorded::New } else { Recorded::Known })
    }

    fn conflicts(&self, player: &PlayerId, account: Option<u64>) -> bool {
        let id = hex(player);
        match self.links.links.get(&id) {
            Some(link) => account != Some(link.account),
            None => account.is_some_and(|account| self.links.links.values().any(|link| link.account == account)),
        }
    }

    fn vouched_lately(&self, account: u64, now: u64) -> bool {
        self.links.links.values().any(|link| link.account == account && link.within(GRACE, now))
    }
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

fn hex(player: &PlayerId) -> String {
    // The redaction rule only hides text that looks like words; an ID may, so its bytes go in one at a time.
    player.iter().filter_map(|byte| trace::hex_prefix(&[*byte], false)).collect()
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const NOW: u64 = 1_800_000_000;
    const SERVER: [u8; 32] = [0x2a; 32];
    const KEY: [u8; 32] = [0x0b; 32];
    const NONCE: [u8; 32] = [0x0c; 32];
    const HERE: Login = Login { server_id: &SERVER, public_key: &KEY, nonce: &NONCE };

    fn issuer(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }
    fn pinned(seeds: &[u8]) -> IssuerKeys {
        let lines: Vec<String> = seeds.iter().map(|s| text(issuer(*s).verifying_key().as_bytes())).collect();
        IssuerKeys::parse(&lines.join("\n")).unwrap()
    }
    fn text(bytes: &[u8]) -> String {
        bytes.iter().map(|b| trace::hex_prefix(&[*b], false).unwrap()).collect()
    }
    fn statement(seed: u8, player: u8, login: &Login, issued: u64, expires: u64) -> Vec<u8> {
        let key = issuer(seed);
        let mut out = vec![VERSION];
        out.extend(&Sha256::digest(key.verifying_key().as_bytes())[..8]);
        out.extend([player; 16]);
        out.extend(issued.to_le_bytes());
        out.extend(expires.to_le_bytes());
        let message = [DOMAIN, &out, login.server_id, login.public_key, login.nonce].concat();
        out.extend(key.sign(&message).to_bytes());
        out
    }
    fn fresh(player: u8) -> Vec<u8> {
        statement(7, player, &HERE, NOW, NOW + 120)
    }

    #[test]
    fn the_issuers_own_example_passes() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../identity/vectors.json")).unwrap();
        let of = |name: &str| v[name].as_str().unwrap();
        let bytes: Vec<u8> = unhex::<STATEMENT_BYTES>(of("assertion")).unwrap().into();
        let keys = IssuerKeys::parse(of("public_key")).unwrap();
        let [server, key, nonce] = ["server", "key", "nonce"].map(|name| unhex::<32>(of(name)).unwrap());
        let login = Login { server_id: &server, public_key: &key, nonce: &nonce };
        let player = keys.verify(&bytes, &login, v["now"].as_u64().unwrap()).unwrap();
        assert_eq!(hex(&player), of("player"));
    }

    #[test]
    fn a_statement_for_another_login_is_refused() {
        let (keys, bytes, other) = (pinned(&[7]), fresh(1), [9; 32]);
        assert_eq!(keys.verify(&bytes, &HERE, NOW), Ok([1; 16]));
        for login in [
            Login { server_id: &other, ..HERE },  // replayed on another server
            Login { public_key: &other, ..HERE }, // by somebody with another key
            Login { nonce: &other, ..HERE },      // or at another login
        ] {
            assert_eq!(keys.verify(&bytes, &login, NOW), Err(Refusal::WrongSignature));
        }
        for login in [Login { public_key: &KEY[1..], ..HERE }, Login { nonce: &[], ..HERE }] {
            assert_eq!(keys.verify(&bytes, &login, NOW), Err(Refusal::Malformed));
        }
    }

    #[test]
    fn only_a_pinned_key_and_the_one_algorithm_count() {
        let keys = pinned(&[7, 8]);
        assert!(keys.verify(&statement(8, 1, &HERE, NOW, NOW + 120), &HERE, NOW).is_ok(), "the next key");
        let stranger = statement(9, 1, &HERE, NOW, NOW + 120);
        assert_eq!(keys.verify(&stranger, &HERE, NOW), Err(Refusal::UnknownKey));
        let mut borrowed = stranger;
        borrowed[1..9].copy_from_slice(&fresh(1)[1..9]);
        assert_eq!(keys.verify(&borrowed, &HERE, NOW), Err(Refusal::WrongSignature), "a pinned key's ID");
        for version in [0, 2, 255] {
            let mut bytes = fresh(1);
            bytes[0] = version;
            assert_eq!(keys.verify(&bytes, &HERE, NOW), Err(Refusal::UnknownVersion));
        }
    }

    #[test]
    fn time_is_checked_with_room_for_a_wrong_clock() {
        let keys = pinned(&[7]);
        let at = |issued, expires, now| keys.verify(&statement(7, 1, &HERE, issued, expires), &HERE, now);
        assert!(at(NOW, NOW + 120, NOW + 119 + SKEW).is_ok());
        assert_eq!(at(NOW, NOW + 120, NOW + 120 + SKEW), Err(Refusal::Expired));
        assert!(at(NOW, NOW + 120, NOW - SKEW).is_ok());
        assert_eq!(at(NOW, NOW + 120, NOW - SKEW - 1), Err(Refusal::Expired));
        assert_eq!(at(NOW, NOW + MAX_LIFETIME + 1, NOW), Err(Refusal::Expired), "lives too long");
        assert_eq!(at(NOW, NOW - 1, NOW), Err(Refusal::Malformed));
        assert_eq!(at(0, u64::MAX, NOW), Err(Refusal::Expired));
        assert_eq!(at(u64::MAX, u64::MAX, NOW), Err(Refusal::Expired));
    }

    #[test]
    fn damage_anywhere_is_refused_without_a_panic() {
        let (keys, good) = (pinned(&[7]), fresh(1));
        for length in 0..good.len() {
            assert_eq!(keys.verify(&good[..length], &HERE, NOW), Err(Refusal::Malformed));
        }
        assert_eq!(keys.verify(&[&good[..], &[0]].concat(), &HERE, NOW), Err(Refusal::Malformed));
        for index in 0..good.len() {
            for bit in 0..8 {
                let mut bytes = good.clone();
                bytes[index] ^= 1 << bit;
                assert!(keys.verify(&bytes, &HERE, NOW).is_err(), "{index}.{bit}");
            }
        }
    }

    #[test]
    fn a_key_file_is_whole_or_refused() {
        let one = text(issuer(1).verifying_key().as_bytes());
        assert!(IssuerKeys::parse(&format!("# ours\n\n {one} \r\n")).is_ok());
        let five: Vec<String> = (1..=5).map(|s| text(issuer(s).verifying_key().as_bytes())).collect();
        let weak = format!("01{}", "00".repeat(31));
        for wrong in ["", "# none", "xyz", &one[2..], &one.to_uppercase(), &weak, &five.join("\n")] {
            assert!(IssuerKeys::parse(wrong).is_err(), "{wrong}");
        }
    }

    fn server(policy: Policy, name: &str) -> LinkedIdentities {
        let path = std::env::temp_dir().join(format!("osfr-links-{}-{name}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        LinkedIdentities { policy, keys: pinned(&[7]), path, links: Links { version: 1, ..Links::default() } }
    }

    #[test]
    fn ignore_reads_nothing_and_accept_never_stops_anybody() {
        let off = LinkedIdentities::open(Policy::Ignore, None, PathBuf::new()).unwrap();
        assert_eq!(off.policy().wire(), None);
        assert_eq!(off.check(Some(&fresh(1)), &HERE, None, false, NOW), Ok(None));
        assert!(LinkedIdentities::open(Policy::Accept, None, PathBuf::new()).is_err(), "no keys");

        let mut accept = server(Policy::Accept, "accept");
        assert_eq!(accept.check(Some(&fresh(1)), &HERE, None, false, NOW), Ok(Some([1; 16])));
        assert_eq!(accept.record(&[1; 16], 5, NOW).unwrap(), Recorded::New);
        for (statement, account) in [(None, None), (Some(b"junk".to_vec()), Some(6)), (Some(fresh(1)), Some(6))] {
            assert_eq!(accept.check(statement.as_deref(), &HERE, account, false, NOW), Ok(None));
        }
        fs::remove_file(&accept.path).unwrap();
    }

    #[test]
    fn require_keeps_one_account_for_each_player() {
        let mut realm = server(Policy::Require, "require");
        let check = |realm: &LinkedIdentities, player: Option<u8>, account, now| {
            let bytes = player.map(|player| statement(7, player, &HERE, now, now + 120));
            realm.check(bytes.as_deref(), &HERE, account, false, now)
        };
        assert_eq!(check(&realm, None, None, NOW), Err(Refusal::Missing));
        assert_eq!(check(&realm, None, Some(5), NOW), Err(Refusal::Missing), "an old account without a shared ID");
        assert_eq!(realm.check(None, &HERE, Some(5), true, NOW), Ok(None), "an admin");
        assert_eq!(check(&realm, Some(1), Some(5), NOW), Ok(Some([1; 16])));
        assert_eq!(realm.record(&[1; 16], 5, NOW).unwrap(), Recorded::New);
        // A new handle does not shake off a ban, and nobody moves an account to another shared ID.
        assert_eq!(check(&realm, Some(1), None, NOW), Err(Refusal::OtherAccount));
        assert_eq!(check(&realm, Some(1), Some(6), NOW), Err(Refusal::OtherAccount));
        assert_eq!(check(&realm, Some(2), Some(5), NOW), Err(Refusal::OtherAccount));
        assert!(realm.record(&[1; 16], 6, NOW).is_err() && realm.record(&[2; 16], 5, NOW).is_err());
        // The issuer is down: a known player gets in for a week, a forged statement never does.
        assert_eq!(check(&realm, None, Some(5), NOW + GRACE - 1), Ok(None));
        assert_eq!(check(&realm, None, Some(5), NOW + GRACE), Err(Refusal::Missing));
        assert_eq!(realm.check(Some(&[0; STATEMENT_BYTES]), &HERE, Some(5), false, NOW), Err(Refusal::UnknownVersion));

        // The links survive a restart; a damaged file stops the start.
        assert_eq!(realm.record(&[1; 16], 5, NOW + GRACE).unwrap(), Recorded::Known);
        let keys = realm.path.with_extension("keys");
        fs::write(&keys, text(issuer(7).verifying_key().as_bytes())).unwrap();
        let open = || LinkedIdentities::open(Policy::Require, Some(&keys), realm.path.clone());
        assert_eq!(check(&open().unwrap(), None, Some(5), NOW + GRACE), Ok(None));
        let link = |id: &str, account| format!("\"{id}\":{{\"account\":{account},\"seen\":1}}");
        let (a, b) = (link(&"01".repeat(16), 5), link(&"02".repeat(16), 5));
        for wrong in ["{".into(), r#"{"version":2,"links":{}}"#.into(), format!("{{\"version\":1,\"links\":{{{a},{b}}}}}"), format!("{{\"version\":1,\"links\":{{{}}}}}", link("x", 1))] {
            fs::write(&realm.path, wrong).unwrap();
            assert!(open().is_err());
        }
        fs::remove_file(&keys).unwrap();
        fs::remove_file(&realm.path).unwrap();
    }

    #[test]
    fn a_visit_dated_in_the_future_does_not_stretch_the_grace() {
        let mut realm = server(Policy::Require, "future");
        let ahead = NOW + 365 * 24 * 3600;
        realm.record(&[1; 16], 5, ahead).unwrap();
        assert_eq!(realm.check(None, &HERE, Some(5), false, ahead), Ok(None));
        assert_eq!(realm.check(None, &HERE, Some(5), false, NOW), Err(Refusal::Missing), "the clock was put right");
        assert_eq!(realm.check(None, &HERE, Some(5), false, ahead - SKEW), Ok(None), "a small correction");
        // The next statement puts the time right again.
        assert_eq!(realm.record(&[1; 16], 5, NOW).unwrap(), Recorded::Known);
        assert_eq!(realm.check(None, &HERE, Some(5), false, NOW), Ok(None));
        fs::remove_file(&realm.path).unwrap();
    }

    #[test]
    fn only_a_new_link_has_to_be_saved() {
        let mut realm = server(Policy::Require, "unsaved");
        realm.path = realm.path.join("no-such-folder").join("links.json");
        assert!(realm.record(&[1; 16], 5, NOW).is_err());
        assert!(realm.links.links.is_empty());
        let link = Link { account: 5, seen: NOW };
        realm.links.links.insert(hex(&[1; 16]), link.clone());
        let later = NOW + REFRESH;
        assert_eq!(realm.check(Some(&statement(7, 1, &HERE, later, later + 120)), &HERE, Some(5), false, later), Ok(Some([1; 16])));
        assert!(matches!(realm.record(&[1; 16], 5, later), Ok(Recorded::KnownUnsaved(_))));
        assert_eq!(realm.links.links.values().collect::<Vec<_>>(), [&link], "the next login tries again");
    }
}
