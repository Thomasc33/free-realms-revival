//! T026: the playtest bundle's frozen activity content loads without `lab`.
//!
//! The temp directory below holds only files copied from `data/content`. The
//! loaders read that directory; none of them falls back to a lab package. The
//! hash pins protect the exact bytes because `kart_entry.json` and
//! `encounters.json` hashes are also embedded in saved character state.

use osfr_tools::{
    character_store::CharacterState,
    derby_gateway::DerbyGateway,
    encounter::EncounterEngine,
    fishing_service::FishingSpots,
    harvest_nodes::GatheringNodes,
    harvesting::{
        self, CHEF_PROFILE_ID, FARMING_LAUNCH_MOVIE, FARMING_PRELOAD_FILE, HarvestContent,
    },
    kart_gateway::{KartGateway, KartGatewayState},
    kart_lobby_native::{self, LobbyNativeBody},
    mining::{self, FIRST_MINING_INSTANCE, MINER_PROFILE_ID, MINING_GAME_ID, Type8Engine},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

const FILES: &[&str] = &[
    "encounters.json",
    "encounter-template.bin",
    "kart_entry.json",
    "kart_lobby.json",
    "kart_gates.json",
    "kart_rows.json",
    "derby_entry.json",
    "derby_gates.json",
    "derby_rows.json",
    "derby_minigames.json",
    "mining.json",
    "harvesting.json",
    "mail_sorting.json",
    "fishing_spots.json",
    "mining_nodes.json",
    "harvest_nodes.json",
];

/// The reviewed activity bytes; F130 restored Mining18's serialized outputs, T221 added the
/// Wildwood and Sandstorm kart gates, T553 added the regional Harvesting games.
const FROZEN_SHA256: &[(&str, &str)] = &[
    (
        "encounters.json",
        "0208f1f8e1d9ff61a342393e061f0d8d3ddd0fb85e99f280430c94948bdb3791",
    ),
    (
        "encounter-template.bin",
        "602c66b1a4ea9fac97eaec2d64c380bee17c33ff86e0aa9fe0b10c1da3bbfc19",
    ),
    (
        "kart_entry.json",
        "3afed1e3ec560ff21975648b597452a7841c187b0012c8acc6f3ded8e654bfd5",
    ),
    (
        "kart_lobby.json",
        "c1045046bc94277ca45fbb08725242316461c000f8ffb6b79c707fda6b846897",
    ),
    (
        "kart_gates.json",
        // P-kart-racing: `gate_rows`, each speedway gate bound to its own MiniGameData row.
        "bfacf40b6265a6dbff0260bdb0a4ed7345f3b9fef879ed134caa0b70f38b5079",
    ),
    (
        "derby_entry.json",
        // Absolute boost refill, panel damage ratio, and a ground-reachable Attack Up turn.
        "c5c40e05378326563c4c03395b207064ade78cbf1b2f2f24376ffc628f3c8e74",
    ),
    (
        "derby_gates.json",
        "2b8ae48ae6668cb745a8a2353dfcdf085568deb8d0bf28d22c020f110a8270cc",
    ),
    (
        "mining.json",
        // L100: Copper Mining (game 91) added on the copper board.
        // L934: Tin, Iron, Silver and Gold Mining (93-99) and Mining Practice (375).
        // P-quest-games: the rich veins' rows 92-100, each its ore board paying the client's
        // bonus gem (malachite, garnet, amethyst, ruby, fire agate).
        // MG (C5): the four clickable powerups and a 5% powerup share on every board (R).
        "1926e7eb8030d6d955a9b6231c0d47a16a8513e3defaedc46015c84d83fe48b2",
    ),
    (
        "harvesting.json",
        // L934: Chugaroot Farm (113) and Thorny Tillage (119).
        // MG (C5): powerups (5%, the four clickables) and locked tiles (8%) (R).
        "542c7436e2011e57ef3ce7746703788af436f92d60620d94f874a63650ccba58",
    ),
    (
        // L103: the six Mail Sorting boards.
        "mail_sorting.json",
        // MG (C5): powerups (5%, the four clickables) and locked tiles (5%) (R); the Wugachug,
        // Snowhill (14) and Shrouded Glade (22) Elite unlock goals, each with its own share (R),
        // noted in the file's rule_notice.
        "ba0e96ad894741dc9640d58922e5530dac868ecbc3342434e8beef05690d80a0",
    ),
];

fn data_content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn tree_hashes(directory: &Path) -> BTreeMap<String, String> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, digest(&fs::read(path).unwrap()))
        })
        .collect()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "osfr-bundle-activity-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        for name in FILES {
            fs::copy(data_content().join(name), path.join(name)).unwrap();
        }
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn frozen_activity_bytes_are_the_reviewed_snapshot() {
    for (name, expected) in FROZEN_SHA256 {
        let bytes = fs::read(data_content().join(name)).unwrap();
        assert_eq!(digest(&bytes), *expected, "{name} changed");
    }
}

/// Every character saves the hash of `kart_entry.json`. Without the step from the file of v0.5.1 to
/// this one, no older character could log in.
#[test]
fn a_save_from_before_the_wildwood_claim_limit_still_loads() {
    const BEFORE: &str = "b01169529a08a9314dc921860fa9c543eeb7772ee64f31d4f070cc9790c8a62a";
    let mut kart = KartGateway::load(&data_content(), None).unwrap().unwrap();
    let now = kart.state().clone();
    let with = |now: &KartGatewayState, hash: &str| {
        let mut save = now.clone();
        save.content_sha256 = hash.into();
        if let Some(race) = &mut save.race {
            race.bounds.max_claims = 128;
        }
        KartGateway::load(&data_content(), Some(save))
    };
    let old = with(&now, BEFORE).unwrap().unwrap();
    assert_eq!(old.state(), &now, "saved again as a character of this content");
    assert!(with(&now, &"0".repeat(64)).is_err(), "any other content is still refused");

    // A save made during a Wildwood race also holds the old limit in the race itself.
    kart.begin(&CharacterState {
        guid: 77,
        zone_id: 0,
        position: [10., 20., 30.],
        rotation: [0., 0., 1.],
    })
    .unwrap();
    let mut register = vec![33, 0, 9, 0];
    register.extend(77u64.to_le_bytes());
    register.extend([0; 8]);
    kart.handle(&register, 1_000).unwrap();
    let racing = kart.state().clone();
    assert!(racing.race.is_some(), "the save holds the race");
    let old = with(&racing, BEFORE).unwrap().unwrap();
    assert_eq!(old.state(), &racing, "the race under way is kept");
}

#[test]
fn bundled_activity_content_loads_without_lab() {
    let scratch = Scratch::new();
    let directory = scratch.path();
    assert!(
        !directory.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../lab")),
        "the fixture must not be the lab package"
    );

    let kart = KartGateway::load(directory, None)
        .expect("kart content loads")
        .expect("kart content is present");
    assert_eq!(
        kart.gate_npcs(),
        &[
            9000000273u64,
            9000000039,
            9500000759,
            9500001020, // L096: the Wildwood turnstile (was Johnny Thunder)
            9500000630
        ][..]
    );

    let derby = DerbyGateway::load(directory, None)
        .expect("derby content loads")
        .expect("derby content is present");
    assert_eq!(
        derby.gate_npcs(),
        &[
            9500001021u64,
            9000000391,
            9000000289,
            9500000731,
            9000000183
        ][..]
    );
    assert_eq!(derby.menu_string_id(), 3053);
    assert_eq!(
        derby
            .rows()
            .iter()
            .map(|row| row.game_id())
            .collect::<Vec<_>>(),
        // L931: the Games window rows 40/41, tutorials 289/290 and quest rows 607-627 join 604.
        [39, 604, 40, 41, 289, 290, 607, 615, 616, 624, 627, 603, 605, 606, 608, 609, 610, 611, 612, 613, 614, 617, 618, 619, 620, 621, 622, 623, 625, 626],
        "the bundle hosts the default derby row, the T791 extra row and the L931 rows"
    );
    let package: Value =
        serde_json::from_slice(&fs::read(directory.join("derby_entry.json")).unwrap()).unwrap();
    assert!(
        package["vehicle"]["definition"].as_array().unwrap().len() > 4,
        "the bundle ships the recovered vehicle definition, not the synthetic fixture"
    );

    let lobby: LobbyNativeBody =
        serde_json::from_slice(&fs::read(directory.join("kart_lobby.json")).unwrap()).unwrap();
    let encoded = kart_lobby_native::encode_inner(&lobby).expect("lobby body encodes");
    assert_eq!(&encoded[..4], &[102, 0, 2, 0]);

    let mining = Type8Engine::load(
        directory,
        mining::CONTENT_FILE,
        MINING_GAME_ID,
        FIRST_MINING_INSTANCE,
        None,
    )
    .expect("mining content loads");
    assert_eq!(mining.profile_id(), MINER_PROFILE_ID);
    assert_eq!(&mining.spec().outputs, &mining::mining_spec().outputs);

    let harvest_content: HarvestContent =
        serde_json::from_slice(&fs::read(directory.join(harvesting::CONTENT_FILE)).unwrap())
            .unwrap();
    harvesting::validate_content(&harvest_content).expect("harvesting content is playable");
    let harvest = Type8Engine::load(
        directory,
        harvesting::CONTENT_FILE,
        111,
        harvesting::FIRST_INSTANCE_ID,
        None,
    )
    .expect("harvesting content loads");
    assert_eq!(harvest.profile_id(), CHEF_PROFILE_ID);
    assert_eq!(harvest.preload_file(), FARMING_PRELOAD_FILE);
    assert_eq!(harvest.launch_movie(), FARMING_LAUNCH_MOVIE);

    // L103: the shipped Mail Sorting file loads (no opening campaign here, so Gameplay skips it).
    let mail = osfr_tools::mail_sorting::load(directory, None).expect("mail sorting content loads");
    let games: Vec<i32> = mail.games().map(|(game, _)| game).collect();
    assert_eq!(games, (376..=381).collect::<Vec<_>>());
    assert!(
        mail.games()
            .all(|(_, spec)| spec.outputs.is_empty() && spec.goals.len() == 4)
    );

    let encounter = EncounterEngine::load(directory, None).expect("encounter content loads");
    assert_eq!(encounter.world().zone_id, 0);
    assert_eq!(encounter.world().name, "FabledRealms");
    let value: Value =
        serde_json::from_slice(&fs::read(directory.join("encounters.json")).unwrap()).unwrap();
    assert_eq!(value["dungeons"][0]["id"], 411);
    assert_eq!(value["world_enemies"].as_array().unwrap().len(), 7);

    let spots = FishingSpots::load(directory)
        .expect("fishing spots load")
        .expect("fishing spots are present");
    assert_eq!(spots.gate_npcs().len(), 6);
    assert!(spots.menu_string_id() > 0);

    let nodes = GatheringNodes::load(directory)
        .expect("node tables load")
        .expect("node tables are present");
    assert!(nodes.actors().count() >= 2);
}

#[test]
fn activity_refusals_leave_the_content_directory_unchanged() {
    let scratch = Scratch::new();
    let directory = scratch.path();
    let before = tree_hashes(directory);

    let mut mining: Value =
        serde_json::from_slice(&fs::read(directory.join("mining.json")).unwrap()).unwrap();
    mining["game_id"] = Value::from(17);
    fs::write(
        directory.join("mining.json"),
        serde_json::to_vec(&mining).unwrap(),
    )
    .unwrap();
    let after_bad_mining = tree_hashes(directory);
    assert_ne!(after_bad_mining, before);
    assert!(
        Type8Engine::load(
            directory,
            mining::CONTENT_FILE,
            MINING_GAME_ID,
            FIRST_MINING_INSTANCE,
            None,
        )
        .is_err(),
        "a board for another game must be refused"
    );
    assert_eq!(
        tree_hashes(directory),
        after_bad_mining,
        "a refused board changed the content"
    );

    fs::copy(
        data_content().join("mining.json"),
        directory.join("mining.json"),
    )
    .unwrap();
    let mut gates: Value =
        serde_json::from_slice(&fs::read(directory.join("kart_gates.json")).unwrap()).unwrap();
    gates["npcs"] = Value::Array(vec![Value::from(9000000273u64), Value::from(9000000273u64)]);
    fs::write(
        directory.join("kart_gates.json"),
        serde_json::to_vec(&gates).unwrap(),
    )
    .unwrap();
    let before_bad_gates = tree_hashes(directory);
    assert!(
        KartGateway::load(directory, None).is_err(),
        "duplicate kart gates must be refused"
    );
    assert_eq!(
        tree_hashes(directory),
        before_bad_gates,
        "a refused gate list changed the content"
    );
}

#[test]
fn python_activity_gate_refuses_loader_invalid_bindings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let python = std::env::var_os("PYTHON").unwrap_or_else(|| "python".into());
    let status = Command::new(python)
        .arg("-I")
        .arg("tests/test_bundle_activity_content.py")
        .current_dir(&root)
        .status()
        .expect("run the Python activity-gate regression");
    assert!(status.success(), "the Python activity gate regressed");
}
