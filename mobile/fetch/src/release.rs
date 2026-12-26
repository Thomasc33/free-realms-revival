//! The list of the server's files in a release, under the launcher's rules (its `release.rs`):
//! Ed25519 with the key in `launcher/release-key.pub`, the tag that was asked for, safe names.
use crate::plan::{valid_hash, valid_path};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use std::collections::BTreeSet;

pub const MANIFEST: &str = "server-manifest.json";
pub const SIGNATURE: &str = "server-manifest.json.sig";
/// The most a list and one file may take, the launcher's limits.
pub const MANIFEST_LIMIT: u64 = 4 << 20;
const FILE_LIMIT: u64 = 2 << 30;
const TOTAL_LIMIT: u64 = 4 << 30;
const FILES: usize = 5_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    tag: String,
    files: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub asset: String,
    /// The tag of the upstream project's release that has this file.
    #[serde(default)]
    pub upstream: Option<String>,
}

/// The key that signs releases, from the launcher's own copy.
pub fn release_key() -> [u8; 32] {
    let text = include_str!("../../../launcher/release-key.pub").trim_end();
    let mut key = [0; 32];
    assert!(valid_hash(text), "the release key is 64 hex digits");
    for (byte, digits) in key.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = std::str::from_utf8(digits).ok().and_then(|d| u8::from_str_radix(d, 16).ok()).expect("hex digits");
    }
    key
}

fn valid_name(text: &str, max: usize) -> bool {
    text.len() <= max
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `content` and `terrain` of the release `tag`, or why its list cannot be trusted. The rest of
/// it, the Windows programs and their web pages, is of no use here; the whole list is still
/// checked.
pub fn read(key: &[u8; 32], tag: &str, manifest: &[u8], signature: &[u8]) -> Result<Vec<Entry>, &'static str> {
    let signature = signature.try_into().map_err(|_| "the signature is malformed")?;
    VerifyingKey::from_bytes(key)
        .and_then(|key| key.verify_strict(manifest, &Signature::from_bytes(signature)))
        .map_err(|_| "the list is not signed by the release key")?;
    let list: Manifest = serde_json::from_slice(manifest).map_err(|_| "the list is not valid")?;
    if list.version != 1 || list.tag != tag {
        return Err("the list is for another release");
    }
    let mut names = BTreeSet::new();
    let mut total = 0;
    for entry in &list.files {
        let upstream = entry.upstream.as_deref().unwrap_or("v0");
        let lower = entry.path.to_ascii_lowercase();
        if !valid_path(&entry.path)
            || lower.split('/').next() == Some("state")
            || !valid_hash(&entry.sha256)
            || !valid_name(&entry.asset, 100)
            || !valid_name(upstream, 32)
            || entry.size > FILE_LIMIT
            || !names.insert(lower)
        {
            return Err("the list has an unsafe entry");
        }
        total += entry.size;
    }
    let inside_a_file = |name: &String| name.match_indices('/').any(|(at, _)| names.contains(&name[..at]));
    if list.files.len() > FILES || total > TOTAL_LIMIT || names.iter().any(inside_a_file) {
        return Err("the list is too large or overlaps");
    }
    let files: Vec<Entry> = list.files.into_iter().filter(|entry| wanted(&entry.path)).collect();
    if files.is_empty() { Err("the release has no content") } else { Ok(files) }
}

fn wanted(path: &str) -> bool {
    path.starts_with("content/") || path.starts_with("terrain/")
}
