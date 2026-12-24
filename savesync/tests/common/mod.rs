//! A synthetic solo world, made and read with the server's own code.
#![allow(dead_code)]
use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::{AccountRole, AccountStore},
    character_store::CharacterState,
    game_store::{self, Snapshot as Save},
    gameplay::Gameplay,
    login_auth::login_handle_hash,
};
use savesync::{Check, Device, Version, World};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "../../../prototype/osfr-tools/tests/common/adventurer.rs"]
mod adventurer;

/// The public key of a test device, from a fixed seed: the server takes real keys only.
pub fn key(seed: u8) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes()
}

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("savesync-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A real world needs the content it was played with; the synthetic one takes the repository's.
pub fn content() -> PathBuf {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../prototype/osfr-tools/data/release");
    std::env::var_os("SAVESYNC_CONTENT").map_or(own, PathBuf::from)
}

pub fn accounts(root: &Path) -> AccountStore {
    AccountStore::load(&root.join("state/identity.accounts.json")).unwrap()
}

pub fn save_path(root: &Path) -> PathBuf {
    root.join("state/characters/1.json")
}

/// What the launcher makes at the first start, and one character who entered the world.
pub fn new_world(root: &Path, key: [u8; 32]) {
    let (state, identity) = (root.join("state"), adventurer::identity(&content()));
    let mut store = AccountStore::new();
    let handle = login_handle_hash("local").unwrap();
    let id = store.create_account(handle, AccountFlags::NEW_ACCOUNT, SlotPolicy { max_characters: 6 }).unwrap();
    store.add_public_key(id, &key).unwrap();
    store.set_account_role_offline(id, AccountRole::Admin).unwrap();
    let path = state.join("identity.accounts.json");
    store.save(&path).unwrap();
    // The server adds characters only through a login, so this one is written in.
    let mut document: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let all = &mut document["store"];
    all["next_character_guid"] = 2.into();
    all["accounts"]["1"]["character_guids"] = json!([1]);
    all["characters"]["1"] = json!({"guid": 1, "owner_account_id": 1, "identity": identity, "world_state": null});
    fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    accounts(root);

    let first = json!({"version": 1, "character": identity});
    fs::write(state.join("identity.json"), first.to_string()).unwrap();
    let mut game = Gameplay::load(&content(), None).unwrap();
    game.apply_identity(&identity).unwrap();
    let character = CharacterState {
        guid: 1,
        zone_id: 0,
        position: [-1166.4146, 4.4816375, 231.05241],
        rotation: [0.52745044, 0.0, -0.84958583],
    };
    fs::create_dir_all(state.join("characters")).unwrap();
    game_store::save(&save_path(root), &Save { character, gameplay: Some(game.state()), pets: None }).unwrap();
    fs::write(state.join("characters/1.social.json"), br#"{"schema_version":1}"#).unwrap();
    // This device's own things.
    fs::write(state.join("whitelist.txt"), "friend\n").unwrap();
    fs::write(state.join("character.json.gateway.lock"), "").unwrap();
    fs::write(state.join("characters/.osfr-gateway.lock"), "").unwrap();
    fs::create_dir_all(root.join("keys")).unwrap();
    fs::write(root.join("keys/server.id"), [7; 32]).unwrap();
}

/// A session: coins are earned, and saved by the server's store.
pub fn play(root: &Path, coins: u32) {
    let path = save_path(root);
    let mut save = game_store::read_snapshot(&path).unwrap();
    save.gameplay.as_mut().unwrap().inventory.coins += coins;
    game_store::save(&path, &save).unwrap();
}

pub fn coins_in(state: &Path) -> u32 {
    let save = game_store::read_snapshot(&state.join("characters/1.json")).unwrap();
    save.gameplay.unwrap().inventory.coins
}

pub fn coins(root: &Path) -> u32 {
    coins_in(&root.join("state"))
}

/// What the phone app, which has the server inside, gives as its check.
pub fn check() -> Check {
    Box::new(|state| {
        let store = AccountStore::load(&state.join("identity.accounts.json")).map_err(|e| e.to_string())?;
        for character in store.characters() {
            let path = state.join(format!("characters/{}.json", character.guid));
            let save = game_store::read_snapshot(&path).map_err(|e| e.to_string())?;
            let mut game = Gameplay::load(&content(), save.gameplay).map_err(|e| e.to_string())?;
            game.apply_identity(&character.identity).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}

pub fn device(name: &str, seed: u8) -> Device {
    Device { name: name.into(), server: Version(0, 5, 1), login_key: key(seed) }
}

pub fn open(root: &Path, name: &str, seed: u8) -> World {
    World::open(root, device(name, seed), Some(check())).unwrap()
}

/// A PC with a world and an empty phone.
pub fn pc_and_phone(scratch: &Scratch) -> (World, World) {
    new_world(&scratch.join("pc"), key(1));
    (open(&scratch.join("pc"), "PC", 1), open(&scratch.join("phone"), "Phone", 2))
}
