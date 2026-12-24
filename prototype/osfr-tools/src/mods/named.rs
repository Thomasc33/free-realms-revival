//! Which packs of this server a player's launcher has put into the player's client. The launcher
//! says so at the login (AUTH2 type 10, `basics::pack_mark`), the login server keeps it beside the
//! account store, and the game server reads it when the character comes in: a player without the
//! files of an area cannot be let in there. Whoever names nothing has nothing.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

fn file(accounts: &Path) -> PathBuf {
    accounts.with_extension("packs.json")
}

fn all(accounts: &Path) -> BTreeMap<u64, BTreeSet<String>> {
    fs::read(file(accounts)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Of the login that is under way, so an older launcher takes back what a newer one said.
pub fn write(accounts: &Path, account: u64, packs: &BTreeSet<String>) -> io::Result<()> {
    let mut all = all(accounts);
    if all.get(&account).map_or(packs.is_empty(), |old| old == packs) {
        return Ok(());
    }
    if packs.is_empty() {
        all.remove(&account);
    } else {
        all.insert(account, packs.clone());
    }
    crate::character_store::replace_bytes(&file(accounts), &serde_json::to_vec(&all)?)
}

pub fn read(accounts: &Path, account: u64) -> BTreeSet<String> {
    all(accounts).remove(&account).unwrap_or_default()
}
