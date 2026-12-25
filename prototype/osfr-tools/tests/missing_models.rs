//! The game has no model of the Oversized Ears for a pixie boy (`inventory::missing_models`): he is
//! never sent them as part of a figure, cannot put them on, by staff or as an item of a mod either, and
//! is not sold them; the save keeps them. A human boy has all.
use osfr_tools::{
    character_admin::{Change, Edit},
    character_store::CharacterState,
    gameplay::{Gameplay, GameplayState},
    identity::{CharacterIdentity, NativeCreation},
    station_cash::Wallet,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const EARS: i32 = 22_928;
/// The same model in an item of a mod.
const MOD_EARS: i32 = 3_500_002;
/// Another Marketplace row, to have a purchase go through.
const DANCE_FLOOR: i32 = 11_037;
const HUMAN_BOY: i32 = 1;
const PIXIE_BOY: i32 = 2;
const HEAD: i32 = 1;
const LINE: &str = "That item does not fit your character.";

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data").join(name)
}

fn enter(model: i32, state: Option<GameplayState>) -> Gameplay {
    enter_with(&data("release"), model, state)
}

fn enter_with(content: &Path, model: i32, state: Option<GameplayState>) -> Gameplay {
    let mut game = Gameplay::load(content, state).unwrap();
    let identity = CharacterIdentity {
        guid: 1,
        first_name: "Ari".into(),
        last_name: "Vale".into(),
        model,
        head: "head.adr".into(),
        hair: "hair.adr".into(),
        model_customization: String::new(),
        face_paint: "none".into(),
        skin_tone: "skin".into(),
        eye_color: 262,
        hair_color: 116,
        gender: 1,
        creation: NativeCreation {
            first_name: "Ari".into(),
            last_name: "Vale".into(),
            temporary_first_name: String::new(),
            temporary_last_name: String::new(),
            choices: [0; 21],
        },
        attachments: Vec::new(),
    };
    game.apply_identity(&identity).unwrap();
    game
}

fn send(game: &mut Gameplay, packet: &[u8]) -> Vec<Vec<u8>> {
    let who = CharacterState { guid: 1, zone_id: 0, position: [0.0; 3], rotation: [1.0, 0.0, 0.0] };
    game.handle_in_world(packet, &who, 1_000).unwrap().replies
}

/// 66/3: one unit from the Marketplace (store 1).
fn order(item: i32) -> Vec<u8> {
    let text = |out: &mut Vec<u8>, text: &str| {
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(text.as_bytes());
    };
    let mut out = vec![66, 0, 3, 0];
    ["", ""].iter().for_each(|t| text(&mut out, t));
    out.extend(item.to_le_bytes());
    ["en_US", "", "", ""].iter().for_each(|t| text(&mut out, t));
    [1, item as u32, 1, 1].iter().for_each(|v| out.extend(v.to_le_bytes()));
    ["0", ""].iter().for_each(|t| text(&mut out, t));
    out
}

fn says(replies: &[Vec<u8>], text: &str) -> bool {
    replies.iter().any(|packet| packet.windows(text.len()).any(|part| part == text.as_bytes()))
}

fn instance(state: &GameplayState) -> Option<i32> {
    state.inventory.items.iter().find(|item| item.definition_id == EARS).map(|item| item.id)
}

fn on_the_head(inventory: &osfr_tools::inventory::InventoryState, job: i32) -> i32 {
    let mut worn = inventory.equipment.iter().filter(|e| (e.profile_id, e.slot) == (job, HEAD));
    worn.next().map_or(0, |entry| entry.item_id)
}

/// A folder for a test, with the world content in `content`.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("missing-models-{name}-{}", std::process::id()));
    let content = folder.join("content");
    fs::create_dir_all(&content).unwrap();
    for from in [data("content"), data("release")] {
        for file in fs::read_dir(from).unwrap().map(|file| file.unwrap().path()) {
            if file.is_file() {
                fs::copy(&file, content.join(file.file_name().unwrap())).unwrap();
            }
        }
    }
    folder
}

/// The clothes that the game has instead of a pack's can lack a model too. No pack may name such ones,
/// but a world's list may be older than that rule.
#[test]
fn a_stand_in_without_a_model_for_the_body_is_not_sent_either() {
    const CAP: i32 = 3_501_010;
    let folder = folder("stand-in");
    let (world, pack) = (folder.join("out"), data("../../../packs/plus-porters-wardrobe"));
    osfr_tools::mods::build(&folder.join("content"), &[pack], &world).unwrap();
    let list = world.join("mods-stand-ins.json");
    let rows = fs::read_to_string(&list).unwrap();
    let game_cap = "freestyle_<race>_<gender>_head_militarycap.adr";
    assert!(rows.contains(game_cap));
    fs::write(&list, rows.replace(game_cap, "freestyle_<race>_<gender>_head_giantears.adr")).unwrap();
    for (body, named, shown) in [
        (PIXIE_BOY, false, None),
        (HUMAN_BOY, false, Some("head_giantears")),
        (PIXIE_BOY, true, Some("wardrobe_<race>_<gender>_cap")),
    ] {
        let mut state = enter_with(&world, body, None).state();
        state.sc_wallet = Some(Wallet { balance: 1_000, welcomed: true, ..Wallet::default() });
        let mut game = enter_with(&world, body, Some(state));
        game.set_packs(named.then(|| "plus-porters-wardrobe".to_owned()).into_iter().collect());
        game.admin_edit(&Edit::AddItems { item_id: CAP, count: 1, equip: false }, 1, 1_000).unwrap();
        // A purchase makes the bag anew: the player keeps body and packs.
        send(&mut game, &order(DANCE_FLOOR));
        assert!(game.state().sc_wallet.unwrap().balance < 1_000);
        let state = game.state();
        let id = state.inventory.items.iter().find(|item| item.definition_id == CAP).unwrap().id;
        let mut packet = vec![42, 0, 3, 0];
        [id, state.profiles.unwrap().active, HEAD].iter().for_each(|v| packet.extend(v.to_le_bytes()));
        let replies = send(&mut game, &packet);
        assert_eq!(says(&replies, LINE), shown.is_none());
        for name in ["head_giantears", "wardrobe_<race>_<gender>_cap"] {
            assert_eq!(says(&replies, name), shown == Some(name), "{body} {named} {name}");
        }
    }
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_body_without_the_model_is_not_sold_or_shown_it_and_cannot_put_it_on() {
    let rich = |model| {
        let mut state = enter(model, None).state();
        state.sc_wallet = Some(Wallet { balance: 1_000, welcomed: true, ..Wallet::default() });
        enter(model, Some(state))
    };
    let balance = |game: &Gameplay| game.state().sc_wallet.map_or(0, |wallet| wallet.balance);

    // Whoever has the model buys the ears, puts them on and wears them after the next login.
    let mut human = rich(HUMAN_BOY);
    send(&mut human, &order(EARS));
    assert!(balance(&human) < 1_000);
    let ears = instance(&human.state()).unwrap();
    let job = human.state().profiles.unwrap().active;
    let put_on = |id: i32| {
        let mut packet = vec![42, 0, 3, 0];
        [id, job, HEAD].iter().for_each(|v| packet.extend(v.to_le_bytes()));
        packet
    };
    assert!(!says(&send(&mut human, &put_on(ears)), LINE));
    let worn = human.state();
    let human = enter(HUMAN_BOY, Some(worn));
    assert_eq!(on_the_head(&human.shown_inventory(), job), ears);
    assert!(says(&[human.profile_attachments(job).unwrap()], "head_giantears"));

    // The other pays nothing and is told why, also right after a purchase that went through.
    let mut pixie = rich(PIXIE_BOY);
    send(&mut pixie, &order(DANCE_FLOOR));
    let left = balance(&pixie);
    assert!(left < 1_000);
    assert!(says(&send(&mut pixie, &order(EARS)), LINE));
    assert_eq!((balance(&pixie), instance(&pixie.state())), (left, None));

    // One who bought them from an older release: worn in the save, not shown, and not put on again.
    let mut state = pixie.state();
    let next = state.inventory.next_instance_id.unwrap() as i32;
    let row = human.state().inventory.items.into_iter().find(|item| item.id == ears).unwrap();
    state.inventory.items.push(osfr_tools::inventory::InventoryItem { id: next, ..row });
    state.inventory.next_instance_id = Some(i64::from(next) + 1);
    let head = |e: &&mut osfr_tools::inventory::EquippedItem| (e.profile_id, e.slot) == (job, HEAD);
    state.inventory.equipment.iter_mut().find(head).unwrap().item_id = next;
    let mut pixie = enter(PIXIE_BOY, Some(state));
    assert_eq!(on_the_head(&pixie.shown_inventory(), job), 0);
    assert!(!says(&[pixie.profile_attachments(job).unwrap()], "head_giantears"));
    let replies = send(&mut pixie, &put_on(next));
    assert!(says(&replies, LINE) && !says(&replies, "head_giantears"));
    assert_eq!(on_the_head(&pixie.state().inventory, job), next, "the save keeps them");

    // Staff cannot dress him in them either, and an undo that would put them on again does not.
    let worn = pixie.state();
    let give = |equip| Edit::AddItems { item_id: EARS, count: 1, equip };
    let refused = pixie.admin_edit(&give(true), 1, 1_000).err().unwrap();
    assert!(format!("{refused:?}").contains("no model"));
    assert!(pixie.state() == worn, "nothing given");
    pixie.admin_edit(&give(false), 1, 1_000).unwrap();
    let mut bare = worn.clone();
    bare.inventory.equipment.iter_mut().find(head).unwrap().item_id = 0;
    let undo = Edit::Apply(Change::between(&worn, &bare).inverse());
    let mut pixie = enter(PIXIE_BOY, Some(bare));
    let undone = pixie.admin_edit(&undo, 1, 1_000).unwrap();
    assert!(!says(&undone.replies, "head_giantears") && undone.nearby.is_empty());
    assert_eq!(on_the_head(&pixie.state().inventory, job), 0);

    // An item of a mod with that model, whatever its capitals.
    let folder = folder("ears");
    let (content, ears_mod) = (folder.join("content"), folder.join("ears"));
    fs::create_dir_all(ears_mod.join("server")).unwrap();
    fs::write(ears_mod.join("mod.json"), r#"{"format":2,"id":"ears","name":"e","version":"1"}"#).unwrap();
    let model = "Freestyle_<race>_<gender>_Head_GiantEars.adr";
    let row = format!(r#"{{"items":[{{"id":{MOD_EARS},"like":{EARS},"model":"{model}"}}]}}"#);
    fs::write(ears_mod.join("server/items.json"), row).unwrap();
    osfr_tools::mods::build(&content, &[ears_mod], &folder.join("out")).unwrap();
    for (body, fits) in [(HUMAN_BOY, true), (PIXIE_BOY, false)] {
        let mut game = enter_with(&folder.join("out"), body, None);
        game.admin_edit(&Edit::AddItems { item_id: MOD_EARS, count: 1, equip: false }, 1, 1_000).unwrap();
        let bag = game.state().inventory.items;
        let id = bag.iter().find(|item| item.definition_id == MOD_EARS).unwrap().id;
        let replies = send(&mut game, &put_on(id));
        assert_eq!((says(&replies, "Head_GiantEars"), says(&replies, LINE)), (fits, !fits));
    }
    fs::remove_dir_all(&folder).unwrap();
}
