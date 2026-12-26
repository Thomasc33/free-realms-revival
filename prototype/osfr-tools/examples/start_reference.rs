//! Writes the start-message folder that many tests read, `lab/references/rust-gateway-reference`: start_reference OUT.
//! The gateway itself builds the 46 messages from `data/content/startup`, as for a player, so the folder holds nothing
//! that this checkout does not. It is not the original capture: tests that ask for that one still fail.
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
    let out = Path::new(&out);
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let state = Gateway::content_state(&content).unwrap();
    let version = startup::content_version(&content);
    let mut gateway = Gateway::load_from_content(&content, state.clone()).unwrap();
    let messages = startup::startup_of(&mut gateway, &state, &version);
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
    assert!(accepted, "the gateway does not accept the folder");
    println!("{} start messages written", messages.len());
}
