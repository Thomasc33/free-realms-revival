//! `identity.accounts.json`, as far as this crate must touch it: which public keys may log in.
//! A snapshot carries none for the player's own account; each device puts its own in.
use crate::{Error, Result, sha256, shown, snapshot::Entry};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// `osfr_tools::account_store::MAX_FILE_BYTES`. Also keeps a hostile file from growing into
/// gigabytes when it is parsed.
const MAX_BYTES: usize = 1 << 20;
pub const FILE: &str = "identity.accounts.json";
/// The handle the launcher enrols its own player under (`launcher/src/local.rs` `LOCAL_HANDLE`).
const LOCAL_HANDLE: &str = "local";
/// `osfr_tools::account_store::MAX_PUBLIC_KEYS`.
const MAX_KEYS: usize = 4;

/// An account that may do more, or less, in a world from elsewhere than in the world that is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// The player's own account.
    pub you: bool,
    /// Their characters; the store has no other name for them.
    pub characters: Vec<String>,
    /// Here: `player`, `builder`, `moderator`, `tester` or `admin`. `None`: no account here yet.
    pub before: Option<String>,
    /// In that world. `None`: they have no account there, and a ban on it is not there either.
    pub after: Option<String>,
    /// Other login keys. Never said of the player: each device keeps its own.
    pub keys: bool,
    /// A mute or a ban differs.
    pub sanctions: bool,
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

    pub fn document(&self) -> &Value {
        &self.document
    }

    /// (guid, displayed name) of the player's own characters.
    pub fn characters(&self) -> Vec<(u64, String)> {
        self.characters_of(&self.owner.to_string())
    }

    /// Whoever is listed here and is one of `had`, the characters who had a save once, without one in
    /// `files`. Only that tells a lost save from a character who never entered the world: even one of
    /// those has other files, such as a friend's request.
    pub fn without(&self, files: &[Entry], had: &BTreeSet<u64>) -> Vec<String> {
        let lost = had - &saved(files);
        self.listed().filter(|(guid, _)| lost.contains(guid)).map(|(_, name)| shown(&name, 80)).collect()
    }

    /// If all of `without` is lost, nothing is left to go on with.
    pub fn check_left(&self, files: &[Entry], without: &[String]) -> Result<()> {
        let saved = saved(files);
        match without {
            [first, ..] if !self.listed().any(|(guid, _)| saved.contains(&guid)) => Err(Error::SaveMissing(first.clone())),
            _ => Ok(()),
        }
    }

    /// Everybody's characters.
    pub fn listed(&self) -> impl Iterator<Item = (u64, String)> {
        self.document["store"]["accounts"].as_object().into_iter().flatten().flat_map(|(id, _)| self.characters_of(id))
    }

    fn characters_of(&self, account: &str) -> Vec<(u64, String)> {
        let store = &self.document["store"];
        let own = store["accounts"][account]["character_guids"].as_array();
        // Once each: a hostile list could name one large save many times.
        let own: BTreeSet<u64> = own.into_iter().flatten().filter_map(Value::as_u64).collect();
        own.into_iter()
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

    /// Every account whose access differs. Without a world here, the player is compared with what
    /// the launcher makes them: admin.
    pub fn access_since(&self, before: Option<&Self>) -> Vec<Access> {
        let find = |accounts: Option<&Self>, id: &str, account: &Value| {
            accounts.is_some_and(|all| all.document["store"]["accounts"][id]["login_name_hash"] == account["login_name_hash"])
        };
        let of = |accounts: Option<&Self>, what: &str, id: &str| {
            accounts.map_or(Value::Null, |all| all.document["store"][what][id].clone())
        };
        let role = |accounts: Option<&Self>, id: &str| shown(of(accounts, "roles", id).as_str().unwrap_or("player"), 20);
        let (mine, theirs) = (before.map(|all| all.owner.to_string()), self.owner.to_string());
        let own = mine.as_deref().unwrap_or(&theirs);
        let mut all = vec![Access {
            you: true,
            characters: Vec::new(),
            before: Some(if before.is_some() { role(before, own) } else { "admin".into() }),
            after: Some(role(Some(self), &theirs)),
            keys: false,
            sanctions: of(before, "sanctions", own) != of(Some(self), "sanctions", &theirs),
        }];
        let gone = before.into_iter().flat_map(Self::others).filter(|(id, account)| !find(Some(self), id, account));
        for (id, account) in self.others().chain(gone) {
            let [here, there] = [before, Some(self)].map(|side| side.filter(|_| find(side, id, account)));
            all.push(Access {
                you: false,
                characters: there.or(here).map_or_else(Vec::new, |side| side.characters_of(id)).into_iter().map(|(_, name)| shown(&name, 80)).collect(),
                before: here.map(|_| role(here, id)),
                after: there.map(|_| role(there, id)),
                keys: of(here, "public_keys", id) != of(there, "public_keys", id),
                sanctions: of(here, "sanctions", id) != of(there, "sanctions", id),
            });
        }
        all.retain(|one| one.before != one.after || one.keys || one.sanctions);
        all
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

/// The characters with a save among `files`. The server restores one from its last good copy.
pub fn saved(files: &[Entry]) -> BTreeSet<u64> {
    let guid = |file: &Entry| {
        let name = file.path.strip_prefix("characters/")?;
        name.strip_suffix(".last-good").unwrap_or(name).strip_suffix(".json")?.parse().ok()
    };
    files.iter().filter_map(guid).collect()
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
