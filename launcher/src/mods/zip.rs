//! Reading a zip file somebody else made.
use super::{MAX_FILE, MAX_FILES, MAX_TOTAL, le};
use crate::{Result, assets::crc32};
use std::collections::HashSet;

/// The files of a zip: stored or deflated, with every size and checksum held to. Folders are left
/// out. Encrypted, split and 64-bit archives are refused.
pub(super) fn unzip(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    const BROKEN: &str = "this zip file is damaged or of an unusual kind.";
    let short = |at: usize| Some(usize::from(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?)));
    let long = |at: usize| Some(le(zip, at)? as usize);
    // The end record is last, before a comment of at most 65,535 bytes.
    let end = (zip.len().saturating_sub(22 + 0xffff)..=zip.len().saturating_sub(22))
        .rev()
        .find(|&at| zip.get(at..at + 4) == Some(b"PK\x05\x06"))
        .ok_or(BROKEN)?;
    let (count, mut at) = (short(end + 10).ok_or(BROKEN)?, long(end + 16).ok_or(BROKEN)?);
    let (mut files, mut names, mut total) = (Vec::new(), HashSet::new(), 0);
    if count > MAX_FILES * 2 {
        return Err("this zip file holds too many files.".into());
    }
    for _ in 0..count {
        let entry = (|| {
            let head = zip.get(at..at + 4)? == b"PK\x01\x02";
            let (flags, method) = (short(at + 8)?, short(at + 10)?);
            let (crc, packed, size) = (le(zip, at + 16)?, long(at + 20)?, long(at + 24)?);
            let (name_length, skip) = (short(at + 28)?, short(at + 30)? + short(at + 32)?);
            let from = long(at + 42)?;
            let name = std::str::from_utf8(zip.get(at + 46..at + 46 + name_length)?).ok()?;
            at += 46 + name_length + skip;
            // The local header repeats the name, with an extra field of its own length.
            let body = from + 30 + short(from + 26)? + short(from + 28)?;
            let good = head && zip.get(from..from + 4)? == b"PK\x03\x04" && flags & 1 == 0 && matches!(method, 0 | 8);
            good.then_some((name.replace('\\', "/"), zip.get(body..body.checked_add(packed)?)?, method, size, crc))
        })();
        let (name, body, method, size, crc) = entry.ok_or(BROKEN)?;
        if name.ends_with('/') {
            continue;
        }
        total += size as u64;
        if size as u64 > MAX_FILE || total > MAX_TOTAL || files.len() >= MAX_FILES {
            return Err("this zip file is too large.".into());
        }
        let bytes = if method == 0 {
            body.to_vec()
        } else {
            miniz_oxide::inflate::decompress_to_vec_with_limit(body, size).map_err(|_| BROKEN)?
        };
        if bytes.len() != size || crc32(&bytes) != crc || !names.insert(name.to_ascii_lowercase()) {
            return Err(BROKEN.into());
        }
        files.push((name, bytes));
    }
    Ok(files)
}
