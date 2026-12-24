//! T316: Merry Vale and Stillwater Crossing drawable NPC rows carry recovered
//! locale greetings.
//!
//! Content only: `NpcInteraction::dialogue_context` already copies
//! `greeting_string_id` into `DialogueContext.body_string_id`, and
//! `gameplay/npc.rs::dialogue_packet_with` writes that body into 26/3. The
//! clicked row's own id is the body, never the nearest locale line.
//!
//! Client evidence re-checked with IDA for T316:
//! - 26/3 handler `0x00aa12e0` calls payload reader `0x00a9ef10` and then
//!   display routine `0x009f5ae0` (ShowDialogFromPacket).
//! - Reader `0x00a9ef10` stores the first payload dword at object `+16`
//!   (`*(_DWORD *)(this + 16) = *v3`) and advances the cursor by 4.
//! - Display `0x009f5ae0` passes `*(_DWORD *)(a2 + 16)` to the `Global.Text`
//!   lookup `0x0097c1e0` immediately before `:SetDialogText`.
//! The body is therefore the first dword after the four-byte family/subtype
//! header, matching `encode_dialogue_26_3`'s `initial_dwords[0]`. The byte
//! layout is pinned by
//! `tests/npc_interaction.rs::dialogue_26_3_synthetic_fixture_round_trips_exact_native_field_order`.
//! Locale ids, hashes, dat lines and speaker proofs are in
//! `notes/Autopilot/T316.md`.
//!
//! The service path (`NpcInteraction::interact` -> `select`) is the same one
//! `gameplay/npc.rs` uses; the dispatch path (`Gameplay::handle_in_world`)
//! drives the real router and `dialogue_packet_with`. The packet builders, the
//! locale line convention and the 26/3 body offset live in the shared
//! `tests/common/npc_greetings.rs` harness; this suite keeps only its own
//! content pins and the one-shot zero-greeting fixture.

#[path = "common/npc_greetings.rs"]
mod npc_greetings;

use npc_greetings::{
    assert_drawable, content_dir, gameplay_dir, gameplay_talk_body, greeting_bindings, locale_rows,
    npc_record, select, service, service_talk_body,
};
use osfr_tools::{
    gameplay::Gameplay,
    npc_interaction::{NpcAction, NpcInteraction, NpcInteractionError, NpcSelection},
    world::NpcVisibility,
    world_text::locale_hash,
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_GREETINGS: usize = 24;

const WARRIOR_GUIDE: &str = "notes/Build Guides/Content/Jobs/Warrior.md";
const POSTMAN_GUIDE: &str = "notes/Build Guides/Content/Jobs/Postman.md";
const CHEF_GUIDE: &str = "notes/Build Guides/Content/Jobs/Chef.md";
const WIZARD_GUIDE: &str = "notes/Build Guides/Content/Jobs/Wizard.md";
const BRAWLER_GUIDE: &str = "notes/Build Guides/Content/Jobs/Brawler.md";
const FISHERMAN_GUIDE: &str = "notes/Build Guides/Content/Jobs/Fisherman.md";
const MERRY_VALE_GUIDE: &str = "notes/Build Guides/Content/NPCs/NPCs - Merry Vale.md";
const STILLWATER_GUIDE: &str = "notes/Build Guides/Content/NPCs/NPCs - Stillwater Crossing.md";

/// One edited row: content key, the `Global.Text` id the client looks up, its
/// JenkinsLookup2 hash, the physical stock-locale line, the speaker proof and
/// the 49/1 quest intro when the line is that quest's offer speech.
struct Greeting {
    npc_id: u64,
    file: &'static str,
    greeting: u32,
    hash: u32,
    dat_line: u32,
    proof_guide: &'static str,
    proof_line: u32,
    region_line: u32,
    quest: Option<(&'static str, u32)>,
}

const NEW_GREETINGS: [Greeting; 17] = [
    Greeting {
        npc_id: 9000000222,
        file: "merry_vale.json",
        greeting: 71035,
        hash: 2377109724,
        dat_line: 62495,
        proof_guide: WARRIOR_GUIDE,
        proof_line: 94,
        region_line: 45,
        quest: Some(("warrior.json", 3150008)),
    },
    Greeting {
        npc_id: 9000000030,
        file: "merry_vale.json",
        greeting: 71067,
        hash: 2242122283,
        dat_line: 59014,
        proof_guide: WARRIOR_GUIDE,
        proof_line: 94,
        region_line: 46,
        quest: None,
    },
    Greeting {
        npc_id: 9000000174,
        file: "merry_vale.json",
        greeting: 117035,
        hash: 1942512514,
        dat_line: 51179,
        proof_guide: POSTMAN_GUIDE,
        proof_line: 88,
        region_line: 43,
        quest: Some(("postman.json", 3130012)),
    },
    Greeting {
        npc_id: 9500000371,
        file: "merry_vale.json",
        greeting: 427481,
        hash: 13348600,
        dat_line: 337,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 115,
        region_line: 115,
        quest: None,
    },
    Greeting {
        npc_id: 9000000044,
        file: "merry_vale.json",
        greeting: 71783,
        hash: 217741357,
        dat_line: 5717,
        proof_guide: CHEF_GUIDE,
        proof_line: 118,
        region_line: 41,
        quest: Some(("chef.json", 3050022)),
    },
    Greeting {
        npc_id: 9500000417,
        file: "merry_vale.json",
        greeting: 387081,
        hash: 2145785937,
        dat_line: 56498,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 90,
        region_line: 90,
        quest: None,
    },
    Greeting {
        npc_id: 9500000420,
        file: "merry_vale.json",
        greeting: 41743,
        hash: 3010630538,
        dat_line: 79507,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 72,
        region_line: 72,
        quest: None,
    },
    Greeting {
        npc_id: 9500000424,
        file: "merry_vale.json",
        greeting: 441732,
        hash: 3419032289,
        dat_line: 90415,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 196,
        region_line: 100,
        quest: None,
    },
    Greeting {
        npc_id: 9500000427,
        file: "merry_vale.json",
        greeting: 141684,
        hash: 1290681492,
        dat_line: 34188,
        proof_guide: WIZARD_GUIDE,
        proof_line: 92,
        region_line: 44,
        quest: Some(("wizard.json", 3160014)),
    },
    Greeting {
        npc_id: 9500000400,
        file: "merry_vale.json",
        greeting: 73922,
        hash: 1124293448,
        dat_line: 29803,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 32,
        region_line: 32,
        quest: None,
    },
    Greeting {
        npc_id: 9500000381,
        file: "merry_vale.json",
        greeting: 387043,
        hash: 2082414646,
        dat_line: 54875,
        proof_guide: MERRY_VALE_GUIDE,
        proof_line: 76,
        region_line: 76,
        quest: None,
    },
    Greeting {
        npc_id: 9000000038,
        file: "stillwater_crossing.json",
        greeting: 116793,
        hash: 1220502472,
        dat_line: 32325,
        proof_guide: STILLWATER_GUIDE,
        proof_line: 44,
        region_line: 44,
        quest: None,
    },
    Greeting {
        npc_id: 9500000785,
        file: "stillwater_crossing.json",
        greeting: 388502,
        hash: 3566246703,
        dat_line: 94453,
        proof_guide: BRAWLER_GUIDE,
        proof_line: 125,
        region_line: 49,
        quest: Some(("brawler.json", 3030022)),
    },
    Greeting {
        npc_id: 9000000196,
        file: "stillwater_crossing.json",
        greeting: 116508,
        hash: 1942927184,
        dat_line: 51192,
        proof_guide: BRAWLER_GUIDE,
        proof_line: 113,
        region_line: 50,
        quest: Some(("brawler.json", 3030017)),
    },
    Greeting {
        npc_id: 9000000103,
        file: "stillwater_crossing.json",
        greeting: 116777,
        hash: 3160199473,
        dat_line: 83418,
        proof_guide: STILLWATER_GUIDE,
        proof_line: 45,
        region_line: 45,
        quest: None,
    },
    Greeting {
        npc_id: 9000000096,
        file: "stillwater_crossing.json",
        greeting: 116496,
        hash: 724072415,
        dat_line: 19001,
        proof_guide: CHEF_GUIDE,
        proof_line: 103,
        region_line: 46,
        quest: Some(("chef.json", 3050017)),
    },
    Greeting {
        npc_id: 9000000181,
        file: "stillwater_crossing.json",
        greeting: 408272,
        hash: 2663118808,
        dat_line: 70112,
        proof_guide: FISHERMAN_GUIDE,
        proof_line: 32,
        region_line: 47,
        quest: None,
    },
];

/// The two bindings that already existed in the two owned files (W126). The
/// other ninety-two pre-existing bindings are pinned by the suites that own
/// their regions; this suite proves their rows were not disturbed through the
/// non-target-row comparison below.
const OWNED_PRE_EXISTING: [(&str, u64, u32); 2] = [
    ("merry_vale.json", 9500000430, 41268),
    ("stillwater_crossing.json", 9500000786, 116463),
];

/// Drawable rows with no recovered first-person speaker line, one per owned
/// file. They stay blank and must not inherit another row's body. T381 bound
/// Mayor McFairy (9500000405), so the Merry Vale control moved to Madison.
const BLANK_MERRY_VALE: u64 = 9500000404;
const BLANK_STILLWATER: u64 = 9000000227;

/// A bound row carried into the zero-greeting fixture as the control: it must
/// keep sending its own id so the fixture is not a bypass.
const CONTROL_ROW: u64 = 9500000371;

fn region_guide(file: &str) -> &'static str {
    match file {
        "merry_vale.json" => MERRY_VALE_GUIDE,
        "stillwater_crossing.json" => STILLWATER_GUIDE,
        other => panic!("not an owned region file: {other}"),
    }
}

/// A throwaway copy of the shipped gameplay content plus a one-row-region NPC
/// fixture: the blank control with an explicit `greeting_string_id: 0` and one
/// bound control row. Removed when the test ends.
struct FixtureDir(PathBuf);

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn zero_greeting_fixture() -> FixtureDir {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after the epoch")
        .as_nanos();
    let target =
        std::env::temp_dir().join(format!("osfr-t316-zero-{}-{stamp}", std::process::id()));
    fs::create_dir_all(target.join("npcs")).expect("fixture npcs directory");
    for entry in fs::read_dir(gameplay_dir()).expect("gameplay content directory") {
        let entry = entry.expect("gameplay content entry");
        if entry.path().is_file() {
            fs::copy(entry.path(), target.join(entry.file_name()))
                .expect("copied gameplay content");
        }
    }
    // The Coin Shop validates the full store schema, so the real catalogue is
    // copied; the fixture sells nothing, and `NpcInteraction::load` requires
    // the empty vendor list next to `npcs/`.
    fs::copy(
        content_dir().join("stores.json"),
        target.join("stores.json"),
    )
    .expect("copied store catalogue");
    fs::write(
        target.join("vendors.json"),
        br#"{"schema_version":1,"vendors":[]}"#,
    )
    .expect("fixture vendors");
    fs::write(
        target.join("zones.json"),
        br#"{"schema_version":1,"records":[]}"#,
    )
    .expect("fixture zones");
    fs::write(
        target.join("npc_spawns_extra.json"),
        br#"{"schema_version":1,"records":[]}"#,
    )
    .expect("fixture extra spawns");
    let mut record = npc_record("merry_vale.json", BLANK_MERRY_VALE);
    record["greeting_string_id"] = Value::from(0);
    let region = serde_json::json!({
        "schema_version": 1,
        "region_page": "Merry Vale",
        "region_zone_id": 9,
        "records": [record, npc_record("merry_vale.json", CONTROL_ROW)],
    });
    fs::write(
        target.join("npcs/merry_vale.json"),
        serde_json::to_vec(&region).expect("fixture NPC region"),
    )
    .expect("fixture NPC rows");
    FixtureDir(target)
}

/// Every edited row: one client source and one `(R)` policy source, a drawable
/// spawned row, and a locale id that resolves on its cited physical line.
/// `edited.len() <= 24` is the cap; the note lists the 37 drawable rows left
/// blank.
#[test]
fn every_edited_row_has_resolved_client_provenance() {
    assert!(
        NEW_GREETINGS.len() <= MAX_GREETINGS,
        "the slice binds at most {MAX_GREETINGS} rows"
    );
    let wanted: BTreeSet<u32> = NEW_GREETINGS.iter().map(|target| target.hash).collect();
    let locale = locale_rows(&wanted);
    let visibility =
        NpcVisibility::load(&content_dir()).expect("the production visibility loader accepts it");
    let mut greeting_ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    for target in &NEW_GREETINGS {
        assert!(
            target.greeting > 0,
            "NPC {}: greeting must be positive",
            target.npc_id
        );
        assert!(
            greeting_ids.insert(target.greeting),
            "NPC {}: greeting {} reused",
            target.npc_id,
            target.greeting
        );
        assert!(
            targets.insert((target.file.to_owned(), target.npc_id)),
            "NPC {}: duplicate target row",
            target.npc_id
        );

        let record = npc_record(target.file, target.npc_id);
        assert_eq!(
            record["greeting_string_id"].as_u64(),
            Some(u64::from(target.greeting)),
            "NPC {}: greeting binding",
            target.npc_id
        );
        assert_drawable(&record, target.npc_id);
        assert_eq!(
            visibility.content_key(target.npc_id),
            Some(target.npc_id),
            "NPC {} is not spawned by NpcVisibility",
            target.npc_id
        );

        let sources = record["field_sources"]["greeting_string_id"]
            .as_array()
            .unwrap_or_else(|| panic!("NPC {}: greeting sources", target.npc_id));
        assert_eq!(
            sources.len(),
            2,
            "NPC {}: one client and one reconstructed source",
            target.npc_id
        );
        let client = sources
            .iter()
            .find(|source| source["kind"] == "client")
            .unwrap_or_else(|| panic!("NPC {}: client source", target.npc_id));
        let reconstructed = sources
            .iter()
            .find(|source| source["kind"] == "reconstructed")
            .unwrap_or_else(|| panic!("NPC {}: reconstructed source", target.npc_id));
        assert!(
            reconstructed["evidence"].as_str().is_some_and(|evidence| {
                evidence.starts_with("(R)") && evidence.contains("fixed default Talk greeting")
            }),
            "NPC {}: the reconstruction must be labelled (R) fixed-default policy",
            target.npc_id
        );
        let evidence = client["evidence"].as_str().unwrap_or_default();
        for expected in [
            format!("Global.Text.{}", target.greeting),
            format!("JenkinsLookup2 hash {}", target.hash),
            format!("line {}", target.dat_line),
            format!("{} line {}", target.proof_guide, target.proof_line),
            format!("{} line {}", region_guide(target.file), target.region_line),
        ] {
            assert!(
                evidence.contains(&expected),
                "NPC {}: source must name {expected:?}",
                target.npc_id
            );
        }
        if let Some((quest_file, quest_id)) = target.quest {
            assert!(
                evidence.contains(&format!(
                    "data/content/quests/{quest_file} quest {quest_id}"
                )),
                "NPC {}: source must name its quest record",
                target.npc_id
            );
        }

        // Resolve the id the way the client does: hash Global.Text.<id>, then
        // find that hash on the cited physical locale line.
        assert_eq!(
            locale_hash(i32::try_from(target.greeting).expect("stock locale id fits i32")),
            target.hash,
            "NPC {}: greeting id must be a Global.Text key, not a raw hash",
            target.npc_id
        );
        let (line, text) = locale
            .get(&target.hash)
            .unwrap_or_else(|| panic!("NPC {}: locale hash missing", target.npc_id));
        assert_eq!(
            *line, target.dat_line as usize,
            "NPC {}: en_us_data.dat line",
            target.npc_id
        );
        assert!(
            !text.trim().is_empty(),
            "NPC {}: empty locale text",
            target.npc_id
        );
    }

    // Every other binding in `npcs/*.json` must stay disjoint from these ids;
    // this is the cross-file check the exact-set comparison could not make.
    let pre_existing: BTreeSet<u32> = greeting_bindings()
        .into_iter()
        .filter(|((file, npc_id), _)| !targets.contains(&(file.clone(), *npc_id)))
        .map(|(_, greeting)| greeting)
        .collect();
    assert!(!pre_existing.is_empty(), "the NPC content has greetings");
    assert!(
        greeting_ids.is_disjoint(&pre_existing),
        "a new greeting reuses an existing binding"
    );
}

#[test]
fn merry_vale_and_stillwater_rows_send_their_greeting_in_26_3() {
    // Service path: the context the router copies into the 26/3 body.
    let mut interaction = service();
    for target in &NEW_GREETINGS {
        assert_eq!(
            service_talk_body(&mut interaction, target.npc_id),
            Some(target.greeting),
            "NPC {}: service Talk body",
            target.npc_id
        );
    }

    // Dispatch path: gateway -> Gameplay -> gameplay/npc.rs -> dialogue_packet_with.
    let mut game = Gameplay::load(&gameplay_dir(), None).expect("gameplay content loads");
    for target in &NEW_GREETINGS {
        assert_eq!(
            gameplay_talk_body(&mut game, target.file, target.npc_id),
            target.greeting,
            "NPC {}: in-world 26/3 body",
            target.npc_id
        );
    }

    // A reconnect rebuilds the same static content; the body is not session state.
    let first = &NEW_GREETINGS[0];
    assert_eq!(
        service_talk_body(&mut service(), first.npc_id),
        Some(first.greeting),
        "NPC {}: a fresh loader sends the same body",
        first.npc_id
    );
}

#[test]
fn a_zero_or_missing_greeting_falls_back_to_no_body() {
    let mut interaction = service();
    let blanks = [
        ("merry_vale.json", BLANK_MERRY_VALE),
        ("stillwater_crossing.json", BLANK_STILLWATER),
    ];
    for (file, npc_id) in blanks {
        let record = npc_record(file, npc_id);
        assert!(
            record.get("greeting_string_id").is_none()
                || record["greeting_string_id"].as_u64() == Some(0),
            "NPC {npc_id}: the blank control must stay blank"
        );
        assert_drawable(&record, npc_id);
        assert_eq!(
            service_talk_body(&mut interaction, npc_id),
            None,
            "NPC {npc_id}: an NPC without a greeting has no body"
        );

        // A refused choice must leave the menu usable (F271): select Talk
        // directly on the still-open menu, with no second `interact`, so this
        // fails if `select` consumes the open menu on `InvalidOption`.
        let (zone, position) = interaction.location(npc_id).unwrap();
        let menu = interaction.interact(npc_id, zone, position, None).unwrap();
        let talk = menu
            .options
            .iter()
            .find(|option| option.action == NpcAction::Talk)
            .expect("the blank NPC offers Talk")
            .id;
        assert!(matches!(
            interaction.select(&select(npc_id, i32::MAX as u32), zone, position, None),
            Err(NpcInteractionError::InvalidOption)
        ));
        match interaction.select(&select(npc_id, talk as u32), zone, position, None) {
            Ok(NpcSelection::Talk(context)) => assert_eq!(
                context.body_string_id, None,
                "the refused choice must not consume the menu or inject a body"
            ),
            _ => panic!("the refused choice must leave the menu usable"),
        }
        // An unknown NPC id resolves to no row at all; a client cannot choose a body.
        assert!(matches!(
            interaction.interact(123, zone, position, None),
            Err(NpcInteractionError::UnknownNpc)
        ));
    }
    assert!(
        NEW_GREETINGS.iter().all(|target| target.greeting != 0),
        "zero is not a recovered greeting id"
    );

    // rc-0136: the real router sends the person's own line, never a zero body, and
    // no borrowed id.
    let mut game = Gameplay::load(&gameplay_dir(), None).expect("gameplay content loads");
    for (file, npc_id) in blanks {
        assert_eq!(
            gameplay_talk_body(&mut game, file, npc_id),
            npc_greetings::own_line(npc_id),
            "NPC {npc_id}: no invented locale id"
        );
    }

    // An explicit `greeting_string_id: 0` is the `Some(0)` case, not the missing
    // block. The fixture keeps the blank control and one bound control row so a
    // fallback to another row's id would show up as the wrong body.
    let fixture = zero_greeting_fixture();
    let mut fixture_interaction =
        NpcInteraction::load(&fixture.0.join("npcs"), &fixture.0.join("stores.json"))
            .expect("the zero-greeting fixture loads through the real NPC loader");
    let control = NEW_GREETINGS
        .iter()
        .find(|target| target.npc_id == CONTROL_ROW)
        .expect("the bound control row is one of the edited rows");
    assert_eq!(
        service_talk_body(&mut fixture_interaction, BLANK_MERRY_VALE),
        Some(0),
        "an explicit zero greeting is carried as Some(0), not dropped or borrowed"
    );
    assert_eq!(
        service_talk_body(&mut fixture_interaction, CONTROL_ROW),
        Some(control.greeting),
        "the fixture still sends a bound row's own id"
    );
    let mut fixture_game =
        Gameplay::load(&fixture.0, None).expect("the fixture gameplay content loads");
    assert_eq!(
        gameplay_talk_body(&mut fixture_game, "merry_vale.json", BLANK_MERRY_VALE),
        139_503,
        "an explicit zero greeting without a lines file says the stock Hello!, not a zero 26/3 body"
    );
    assert_eq!(
        gameplay_talk_body(&mut fixture_game, "merry_vale.json", CONTROL_ROW),
        control.greeting,
        "the fixture's bound control row still sends its own 26/3 body"
    );
}

#[test]
fn the_older_greetings_are_unchanged() {
    for (file, npc_id, greeting) in OWNED_PRE_EXISTING {
        assert_eq!(
            npc_record(file, npc_id)["greeting_string_id"].as_u64(),
            Some(u64::from(greeting)),
            "existing binding {npc_id} in {file} changed"
        );
    }
}

#[test]
fn the_content_stays_within_the_loader_bounds() {
    // `NpcInteraction::load` is the bounds gate: it enforces the 8 MiB per
    // file, 32 MiB total and 20,000-record limits over every `npcs/*.json`.
    let _ = service();

    for target in &NEW_GREETINGS {
        let record = npc_record(target.file, target.npc_id);
        assert!(
            record["greeting_string_id"]
                .as_u64()
                .is_some_and(|greeting| greeting > 0 && greeting <= u64::from(u32::MAX)),
            "NPC {}: greeting id",
            target.npc_id
        );
        for source in record["field_sources"]["greeting_string_id"]
            .as_array()
            .unwrap()
        {
            let evidence = source["evidence"].as_str().unwrap_or_default();
            assert!(
                !evidence.trim().is_empty(),
                "NPC {}: empty source evidence",
                target.npc_id
            );
            assert!(
                !evidence.chars().any(char::is_control),
                "NPC {}: control character in source",
                target.npc_id
            );
            assert!(
                evidence.len() <= 4096,
                "NPC {}: source evidence too long",
                target.npc_id
            );
            if source["kind"] == "reconstructed" {
                assert!(
                    evidence.starts_with("(R)"),
                    "NPC {}: (R) sources must start with (R)",
                    target.npc_id
                );
            }
        }
    }
}
