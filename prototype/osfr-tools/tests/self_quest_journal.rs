//! T623: the login self data (opcode 12) lists only the character's own quests.
//!
//! The captured template (`lab/references/rust-gateway-reference/0007-login.bin`) carries the
//! original character's 25 active quests, then the tail `241, 2513, true, 10, 30` (completed
//! count, selected quest, auto-switch, the two quest limits; reader `00940c60`). Every
//! character used to inherit them: a new one's Other Quests page showed 25/30.
//!
//! Driven through the real `Gateway` with the real capture, once with opening content and once
//! with the local-quest content only (no `opening.json`).
use osfr_tools::{
    gameplay::GameplayState,
    gateway::Gateway,
    startup_selfdata::{parse_self_with_quest_bindings, QuestRecords},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const SPLIT_QUEST: u32 = 3_150_005; // Warrior: Achieve Level 5 (`data/content/quests/warrior.json`)

fn lab() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../lab")
}

fn reference() -> PathBuf {
    lab().join("references/rust-gateway-reference")
}

/// The opening gameplay content the other gateway suites load (read only).
fn opening_content() -> PathBuf {
    lab().join("references/opening-anvil-placement-v1/content")
}

/// The same pack without class or opening content: only the local quests (1617, 900001).
struct LocalQuests(PathBuf);

impl LocalQuests {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "osfr-t623-local-quests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        for file in [
            "inventory.json",
            "categories.json",
            "quests.json",
            "quest-journal.bin",
            "combat.json",
            "combat-template.bin",
        ] {
            fs::copy(opening_content().join(file), directory.join(file)).unwrap();
        }
        Self(directory)
    }
}

impl Drop for LocalQuests {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend((value.len() as u32).to_le_bytes());
    bytes.extend(value.as_bytes());
}

fn wrap(inner: &[u8]) -> Vec<u8> {
    let mut bytes = vec![5, 0, 1];
    bytes.extend((inner.len() as u32).to_le_bytes());
    bytes.extend(inner);
    bytes
}

fn load(content: &Path, saved: Option<GameplayState>) -> Gateway {
    let character = Gateway::reference_state(&reference()).unwrap();
    Gateway::load_gameplay(&reference(), character, content, saved).unwrap()
}

fn login(gateway: &mut Gateway) -> Vec<Vec<u8>> {
    let manifest: Value =
        serde_json::from_slice(&fs::read(reference().join("manifest.json")).unwrap()).unwrap();
    let mut bytes = 1u16.to_le_bytes().to_vec();
    put_string(&mut bytes, "t623-ticket");
    bytes.extend(gateway.state().guid.to_le_bytes());
    put_string(&mut bytes, manifest["client_version"].as_str().unwrap());
    put_string(&mut bytes, "");
    let replies = gateway.handle(&bytes).unwrap().replies;
    // The startup stream, and with gameplay the card window's session ticket after it.
    assert!(matches!(replies.len(), 8 | 9));
    replies
}

/// The quest block of the self data sent at login.
fn journal(gateway: &mut Gateway) -> QuestRecords {
    parse_self_with_quest_bindings(&login(gateway)[7], &[]).quest_records
}

fn ids(records: &QuestRecords) -> Vec<u32> {
    records
        .first
        .iter()
        .map(|record| record.quest_id())
        .collect()
}

/// Completed count, selected quest, auto-switch byte, the two limits (`00940c60`).
fn tail(records: &QuestRecords) -> (i32, i32, u8, i32, i32) {
    let field = |at: usize| i32::from_le_bytes(records.first_tail[at..at + 4].try_into().unwrap());
    (
        field(0),
        field(4),
        records.first_tail[8],
        field(9),
        field(13),
    )
}

/// A fresh character's save, edited as JSON.
fn saved(content: &Path, edit: impl FnOnce(&mut Value)) -> GameplayState {
    let fresh = load(content, None).snapshot().gameplay.unwrap();
    let mut state = serde_json::to_value(fresh).unwrap();
    edit(&mut state);
    serde_json::from_value(state).unwrap()
}

/// `(state, current, required, fourth)` of the record's first objective.
fn first_objective(records: &QuestRecords) -> [i32; 4] {
    let tail = records.first[0].objectives[0].tail;
    std::array::from_fn(|index| {
        i32::from_le_bytes(tail[index * 4..index * 4 + 4].try_into().unwrap())
    })
}

#[test]
fn the_capture_is_the_inherited_25_quest_journal() {
    let packet = fs::read(reference().join("0007-login.bin")).unwrap();
    let captured = parse_self_with_quest_bindings(&packet, &[]).quest_records;
    assert_eq!(captured.first.len(), 25);
    assert!(ids(&captured).contains(&1617));
    assert_eq!(tail(&captured), (241, 2513, 1, 10, 30));
}

#[test]
fn fresh_opening_character_sends_the_empty_journal() {
    let records = journal(&mut load(&opening_content(), None));
    assert_eq!(ids(&records), Vec::<u32>::new(), "no inherited quest");
    // The client's empty form: count 0, then the tail with nothing completed or selected, and
    // the limits the server holds a player to, not the capture's 10 and 30.
    assert_eq!(tail(&records), (0, -1, 0, 100, 100));
}

#[test]
fn an_accepted_opening_stage_is_the_only_quest_listed() {
    let content = opening_content();
    let state = saved(&content, |state| {
        state["opening"]["stages"]["910001"]["accepted"] = json!(true);
    });
    let records = journal(&mut load(&content, Some(state)));
    assert_eq!(ids(&records), [910001]);
    let prefix = &records.first[0].prefix;
    assert_eq!(
        prefix[4..8],
        4_419_559i32.to_le_bytes(),
        "the stage's title"
    );
    assert_eq!(records.first[0].objectives.len(), 2);
    assert_eq!(tail(&records), (0, 910_001, 0, 100, 100));
}

#[test]
fn local_quest_journal_keeps_only_1617_with_its_bound_counter() {
    let content = LocalQuests::new();
    let fresh = journal(&mut load(&content.0, None));
    assert_eq!(
        ids(&fresh),
        [1617],
        "1617 starts accepted; 900001 has no record"
    );
    assert_eq!(tail(&fresh), (0, 1617, 0, 10, 30));

    let state = saved(&content.0, |state| {
        state["quests"]["quests"]["1617"]["counts"] = json!([7]);
    });
    let records = journal(&mut load(&content.0, Some(state)));
    assert_eq!(ids(&records), [1617]);
    // The binding (span offset 4112) is the objective's fourth dword; it survives the move.
    assert_eq!(first_objective(&records), [0, 0, 20, 7]);
    assert_eq!(records.first[0], {
        let mut expected = fresh.first[0].clone();
        expected.objectives[0].tail[12..16].copy_from_slice(&7i32.to_le_bytes());
        expected
    });

    let state = saved(&content.0, |state| {
        state["quests"]["quests"]["1617"] =
            json!({"accepted": true, "counts": [20], "completed": true, "rewarded": true});
    });
    let records = journal(&mut load(&content.0, Some(state)));
    assert_eq!(
        ids(&records),
        Vec::<u32>::new(),
        "a rewarded quest leaves the list"
    );
    assert_eq!(tail(&records), (1, -1, 0, 10, 30));
}

#[test]
fn reference_only_session_sends_the_empty_journal() {
    let character = Gateway::reference_state(&reference()).unwrap();
    let mut gateway = Gateway::load(&reference(), character).unwrap();
    let records = journal(&mut gateway);
    assert_eq!(ids(&records), Vec::<u32>::new());
    assert_eq!(tail(&records), (0, -1, 0, 10, 30));
}

/// The record's SuppressStartBanner byte (`0093c840` +36): the last before the reward bundle's
/// leading float in the 34-byte prefix.
const MUTE: usize = 29;

/// The quests a character may hold without a configured limit (`npc_quests.rs`, eligibility).
const FULL_LOG: usize = 100;

/// Shipped job quests that have goals, by id: `(id, required of each goal)`.
fn shipped_quests() -> Vec<(u32, Vec<u32>)> {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content/quests");
    let mut quests = Vec::new();
    for file in ["wiki_quests.json", "warrior.json", "archer.json"] {
        let file: Value = serde_json::from_slice(&fs::read(directory.join(file)).unwrap()).unwrap();
        for quest in file["records"].as_array().unwrap() {
            let goals = quest["objectives"].as_array().unwrap().iter();
            let required: Vec<_> = goals.map(|goal| goal["count"].as_u64().unwrap_or(1) as u32).collect();
            if !required.is_empty() {
                quests.push((quest["id"].as_u64().unwrap() as u32, required));
            }
        }
    }
    quests.sort();
    quests
}

/// Log in and enter with these held quests: the login's journal, then every later quest packet.
/// Neither step may change the save.
fn enter(held: &[(u32, Vec<u32>)], tracked: Option<u32>) -> (QuestRecords, Vec<Vec<u8>>) {
    let content = opening_content();
    let state = saved(&content, |state| {
        for (id, counts) in held {
            state["npc_quests"]["quests"][id.to_string()] =
                json!({"status": "active", "counts": counts});
        }
        state["npc_quests"]["selected_quest_id"] = json!(tracked);
    });
    let mut gateway = load(&content, Some(state));
    let before = gateway.snapshot().gameplay.unwrap().npc_quests;
    let mut replies = login(&mut gateway);
    let records = parse_self_with_quest_bindings(&replies[7], &[]).quest_records;
    replies.extend(gateway.handle(&wrap(&[13, 0])).unwrap().replies);
    replies.extend(gateway.handle(&wrap(&[10, 0])).unwrap().replies);
    assert_eq!(gateway.snapshot().gameplay.unwrap().npc_quests, before);
    let quest_packets = replies
        .iter()
        .filter(|packet| packet.len() > 7 && packet[..3] == [5, 0, 1])
        .map(|packet| packet[7..].to_vec())
        .filter(|body| body.starts_with(&[49, 0]))
        .collect();
    (records, quest_packets)
}

fn of_kind(packets: &[Vec<u8>], kind: u8) -> Vec<&Vec<u8>> {
    let head = [49, 0, kind, 0, 0, 0];
    packets.iter().filter(|body| body.starts_with(&head)).collect()
}

/// A held quest is in the login's journal, unmuted, and no 49/3 adds it a second time. The
/// client keeps a record's mute byte and drops the quest's later messages with it, and a 49/3
/// without that byte would show "Quest Started!" at every login.
#[test]
fn a_held_split_quest_is_in_the_self_data_unmuted_and_in_no_49_3() {
    let (records, packets) = enter(&[(SPLIT_QUEST, vec![0])], None);
    assert_eq!(ids(&records), [SPLIT_QUEST]);
    assert_eq!(records.first[0].prefix[MUTE], 0);
    // Nothing tracked in the save: the client's own choice, its first quest.
    assert_eq!(tail(&records), (0, SPLIT_QUEST as i32, 0, 100, 100));
    assert!(of_kind(&packets, 3).is_empty());
    assert_eq!(of_kind(&packets, 8).len(), 1, "its open goal");
    assert!(of_kind(&packets, 9).is_empty() && of_kind(&packets, 10).is_empty());
}

#[test]
fn no_held_quest_leaves_the_journal_empty() {
    let (records, packets) = enter(&[], None);
    assert_eq!(ids(&records), Vec::<u32>::new());
    assert_eq!(tail(&records), (0, -1, 0, 100, 100));
    assert!([3, 8, 9, 10].iter().all(|kind| of_kind(&packets, *kind).is_empty()));
}

#[test]
fn a_full_log_lists_each_quest_once_and_keeps_the_tracked_one() {
    let mut held = shipped_quests();
    held.truncate(FULL_LOG);
    assert_eq!(held.len(), FULL_LOG);
    held.iter_mut().for_each(|(_, counts)| counts.fill(0));
    let tracked = held[17].0;
    let (records, packets) = enter(&held, Some(tracked));
    let expected: Vec<u32> = held.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids(&records), expected);
    assert!(records.first.iter().all(|record| record.prefix[MUTE] == 0));
    assert_eq!(tail(&records).1, tracked as i32);
    assert!(of_kind(&packets, 3).is_empty());
}

/// The opening campaign's own stage stays first and is not doubled.
#[test]
fn a_held_split_quest_follows_the_opening_stage() {
    let content = opening_content();
    for (tracked, selected) in [(None, 910_001), (Some(SPLIT_QUEST), SPLIT_QUEST as i32)] {
        let state = saved(&content, |state| {
            state["opening"]["stages"]["910001"]["accepted"] = json!(true);
            state["npc_quests"]["quests"][SPLIT_QUEST.to_string()] =
                json!({"status": "active", "counts": [0]});
            state["npc_quests"]["selected_quest_id"] = json!(tracked);
        });
        let records = journal(&mut load(&content, Some(state)));
        assert_eq!(ids(&records), [910_001, SPLIT_QUEST]);
        assert_eq!(tail(&records), (0, selected, 0, 100, 100));
    }
}

/// A goal in the middle of its count keeps it, told silently: byte 22 of the 49/9 (`00c7d593`)
/// and the last of the 49/10 (`00c7d647`) skip the client's notice for old progress.
#[test]
fn a_half_done_goal_comes_back_with_its_count_and_no_notice() {
    let quests = shipped_quests();
    let (id, required) = quests.iter().find(|(_, required)| required[0] > 1).unwrap();
    let mut counts = vec![0; required.len()];
    counts[0] = 1;
    let (records, packets) = enter(&[(*id, counts.clone())], None);
    assert_eq!(ids(&records), [*id]);
    let updates = of_kind(&packets, 9);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0][14..18], 1i32.to_le_bytes(), "the count");
    assert_eq!(updates[0][22], 1, "silent");
    assert!(of_kind(&packets, 10).is_empty());

    // The same goal done: complete, silent as well.
    counts[0] = required[0];
    let (_, packets) = enter(&[(*id, counts)], None);
    let (updates, done) = (of_kind(&packets, 9), of_kind(&packets, 10));
    assert_eq!((updates.len(), done.len()), (1, 1));
    assert_eq!((updates[0][22], *done[0].last().unwrap()), (1, 1));
}
