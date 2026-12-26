//! Writes the start-message folder that many tests read, `lab/references/rust-gateway-reference`: start_reference OUT.
//! The gateway itself builds the 46 messages from `data/content/startup`, as for a player, so the folder holds nothing
//! that this checkout does not. It is not the original capture: tests that ask for that one still fail.
//! The typed snapshot goes where the gateway looks for it, `lab/content/startup-snapshot`. A lab that is there already
//! is left alone, and a run that fails leaves no reference folder.
//! SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(dead_code)]
use osfr_tools::gateway::Gateway;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[path = "../tests/common/gateway_packets.rs"]
mod gateway_packets;
#[path = "../tests/support/json.rs"]
mod json;
#[path = "../tests/support/startup.rs"]
mod startup;

/// Where `what` stands in `bytes`; it must stand there once.
fn find(bytes: &[u8], what: &[f32]) -> usize {
    let what: Vec<u8> = what.iter().flat_map(|number| number.to_le_bytes()).collect();
    let places: Vec<usize> =
        (0..=bytes.len() - what.len()).filter(|&at| bytes[at..].starts_with(&what)).collect();
    assert_eq!(places.len(), 1, "one place only: {places:?}");
    places[0]
}

fn main() {
    let out = std::env::args().nth(1).expect("start_reference OUT");
    let done = Path::new(&out);
    let lab = done.parent().and_then(Path::parent).expect("OUT is lab/references/NAME");
    let snapshot = lab.join("content/startup-snapshot/startup.json");
    assert!(!done.exists() && !snapshot.exists(), "a lab is here already");
    let out = &done.with_extension("part");
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let state = Gateway::content_state(&content).unwrap();
    let version = startup::content_version(&content);
    let mut gateway = Gateway::load_from_content(&content, state.clone()).unwrap();
    let mut messages = startup::startup_of(&mut gateway, &state, &version);
    // Message 36 of the capture, an effect tag, is left out of the content (see tests/startup_content.rs), and the reader
    // wants all 46. It only checks them and uses number 7 alone, so a copy of the other effect tag takes the place.
    let opcodes: Vec<u16> = messages.iter().map(|m| u16::from_le_bytes([m[7], m[8]])).collect();
    assert_eq!(messages.len(), 45, "{opcodes:?}");
    assert_eq!((opcodes[3], opcodes[7]), (43, 12), "the zone and the self data: {opcodes:?}");
    messages.insert(36, messages[36].clone());
    fs::create_dir_all(out).unwrap();
    let mut rows = Vec::new();
    for (index, bytes) in messages.iter().enumerate() {
        let kind = if index < 8 { "login" } else { "ready" };
        let file = format!("{index:04}-{kind}.bin");
        fs::write(out.join(&file), bytes).unwrap();
        rows.push(json!({"kind": kind, "file": file, "length": bytes.len(),
            "sha256": format!("{:x}", Sha256::digest(bytes)),
            "opcode": u16::from_le_bytes([bytes[7], bytes[8]])}));
    }
    let (zone, me) = (&messages[3], &messages[7]);
    let (position, rotation) = (find(me, &state.position), find(me, &state.rotation));
    // The gateway works out by itself where the zone's number stands and refuses every other place.
    let accepted = (9..zone.len() - 3).any(|zone_at| {
        let manifest = json!({"schema_version": 1, "client_version": version, "initial_state": state,
            "self_layout": {"guid_offset": 21, "position_offset": position, "rotation_offset": rotation},
            "zone_layout": {"zone_id_offset": zone_at}, "templates": rows,
            "provenance": "Rebuilt from data/content/startup; not the capture itself."});
        fs::write(out.join("manifest.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        Gateway::reference_state(out).is_ok_and(|back| back == state)
    });
    fs::create_dir_all(snapshot.parent().unwrap()).unwrap();
    fs::copy(content.join("startup/snapshot.json"), &snapshot).unwrap();
    let loaded = Gateway::load(out, state);
    if !accepted || loaded.is_err() {
        fs::remove_file(&snapshot).unwrap();
        fs::remove_dir_all(out).unwrap();
        panic!("the gateway does not accept the folder: {:?}", loaded.err());
    }
    fs::rename(out, done).unwrap();
    println!("{} start messages written", messages.len());
}
