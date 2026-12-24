//! `identity.accounts.json`, as far as this crate must touch it: which public keys may log in.
//! A snapshot carries none for the player's own account; each device puts its own in.
use crate::{Error, Result, sha256, shown};
use serde_json::{Value, json};

/// `osfr_tools::account_store::MAX_FILE_BYTES`. Also keeps a hostile file from growing into
/// gigabytes when it is parsed.
const MAX_BYTES: usize = 1 << 20;
pub const FILE: &str = "identity.accounts.json";
/// The handle the launcher enrols its own player under (`launcher/src/local.rs` `LOCAL_HANDLE`).
const LOCAL_HANDLE: &str = "local";
/// `osfr_tools::account_store::MAX_PUBLIC_KEYS`.
const MAX_KEYS: usize = 4;

/// Someone besides the player whom a world from elsewhere lets in, or lets do more, than the
/// world that is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// Their characters; the store has no other name for them.
    pub characters: Vec<String>,
    /// `player`, `builder`, `moderator`, `tester` or `admin`.
    pub role: String,
    /// They have no account here yet. Otherwise their login keys, role or ban differ.
    pub new: bool,
}

pub struct Accounts {
    document: Value,
    /// The player's own account.
    pub owner: u64,
}

impl Accounts {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Damaged("the accounts are too large"));
        }
        let document: Value = serde_json::from_slice(bytes).map_err(|_| Error::Damaged("the accounts"))?;
        // login_auth.rs `login_handle_hash`: SHA-256 of the handle.
        let wanted = json!(sha256(LOCAL_HANDLE.as_bytes()));
        let owner = document["store"]["accounts"]
            .as_object()
            .and_then(|all| all.iter().find(|(_, account)| account["login_name_hash"] == wanted))
            .and_then(|(id, _)| id.parse().ok())
            .ok_or(Error::NoLocalPlayer)?;
        Ok(Self { document, owner })
    }

    pub fn has_characters(&self) -> bool {
        self.document["store"]["characters"].as_object().is_some_and(|all| !all.is_empty())
    }

    /// (guid, displayed name) of the player's own characters.
    pub fn characters(&self) -> Vec<(u64, String)> {
        self.characters_of(&self.owner.to_string())
    }

    fn characters_of(&self, account: &str) -> Vec<(u64, String)> {
        let store = &self.document["store"];
        let own = store["accounts"][account]["character_guids"].as_array();
        own.into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .map(|guid| {
                let identity = &store["characters"][guid.to_string()]["identity"];
                let part = |name: &str| identity[name].as_str().unwrap_or_default().to_owned();
                (guid, format!("{} {}", part("first_name"), part("last_name")))
            })
            .collect()
    }

    /// Everyone but the player.
    fn others(&self) -> impl Iterator<Item = (&String, &Value)> {
        let own = self.owner.to_string();
        self.document["store"]["accounts"].as_object().into_iter().flatten().filter(move |(id, _)| **id != own)
    }

    pub fn has_others(&self) -> bool {
        self.others().next().is_some()
    }

    pub fn access_since(&self, before: Option<&Self>) -> Vec<Access> {
        let mut changes = Vec::new();
        for (id, account) in self.others() {
            let of = |accounts: &Self, what: &str| accounts.document["store"][what][id].clone();
            let known = before.filter(|before| of(before, "accounts")["login_name_hash"] == account["login_name_hash"]);
            if known.is_some_and(|known| ["public_keys", "roles", "sanctions"].iter().all(|what| of(known, what) == of(self, what))) {
                continue;
            }
            changes.push(Access {
                characters: self.characters_of(id).into_iter().map(|(_, name)| shown(&name, 80)).collect(),
                role: shown(of(self, "roles").as_str().unwrap_or("player"), 20),
                new: known.is_none(),
            });
        }
        changes
    }

    pub fn owner_keys(&self) -> Vec<Value> {
        self.document["store"]["public_keys"][self.owner.to_string()].as_array().cloned().unwrap_or_default()
    }

    /// Replace the owner's keys. `BTreeMap` order makes equal accounts equal bytes.
    pub fn with_owner_keys(mut self, keys: Vec<Value>) -> Result<Vec<u8>> {
        let all = self.document["store"]["public_keys"].as_object_mut().ok_or(Error::Damaged("the accounts"))?;
        for others in all.values_mut().filter_map(Value::as_array_mut) {
            others.retain(|key| !keys.contains(key));
        }
        all.insert(self.owner.to_string(), Value::Array(keys));
        serde_json::to_vec(&self.document).map_err(|_| Error::Damaged("the accounts"))
    }
}

/// The keys the owner had on this device, this device's own among them.
pub fn device_keys(mut before: Vec<Value>, device: &[u8; 32]) -> Vec<Value> {
    let own = json!(device);
    before.retain(|key| *key != own);
    let extra = before.len().saturating_sub(MAX_KEYS - 1);
    before.drain(..extra);
    before.push(own);
    before
}
