//! Which Games window rows a player can start, on the content a release ships (no lab data).
//!
//! A crafting row is shut only by its player: the job, the recipe and its rank. With all three
//! every crafting row starts its own recipe, and what stays shut for everyone is a short list
//! with a reason each, and is not listed unless its tile would be empty. `realm exit` leaves a house
//! lot the way the client's 127/10 does.
use osfr_tools::{
    activity_portal,
    character_store::CharacterState,
    chat::local_request,
    gameplay::{Gameplay, Outcome},
    inventory::InventoryItem,
    recipes::{Recipe, RecipeCatalog},
    zone_transition::ZoneTransition,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[path = "common/content_copy.rs"]
#[allow(dead_code)] // only the release copy is used here
mod content_copy;
#[path = "common/field_battle_fixture.rs"]
#[allow(dead_code)] // only the list decoder is used here
mod field_battle_fixture;

/// Cooking, Forging and Smelting, rows of the client's `ActivityCategories.txt`.
const CRAFTS: [u32; 3] = [12, 14, 21];
/// Racing Tutorial: the lesson's popups and its track are not recovered (`kart_rows.json`).
const RACING_TUTORIAL: u32 = 1048;
/// Treasure War: its movie has not run in a client yet (`treasure_war.json` `open`).
const TREASURE_WAR: u32 = 1078;
const GARAGE: u32 = 1079;
/// A combat job: battle rows ask for one.
const BRAWLER: i32 = 43;
/// Past every job's last rank.
const TOP_XP: u32 = 1_000_000;
const REFRESH: [u8; 4] = [167, 0, 1, 4];

fn shipped() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

/// The release content once per suite.
fn release() -> &'static Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("closed-games-release");
        let _ = fs::remove_dir_all(&dir);
        content_copy::copy_release(&dir);
        dir
    })
}

fn character() -> CharacterState {
    CharacterState {
        guid: 1,
        zone_id: 0,
        position: [-733.952, 9.09, 945.973],
        rotation: [0.0, 0.0, 1.0],
    }
}

fn recipes() -> RecipeCatalog {
    RecipeCatalog::load_runtime(&shipped()).unwrap()
}

/// The recipe a live crafting row starts: the first of its job's recipes on that game.
fn recipe_of(catalog: &RecipeCatalog, game: u32) -> &Recipe {
    (catalog.records.iter())
        .find(|recipe| recipe.minigame_id == Some(game))
        .unwrap_or_else(|| panic!("no recipe runs game {game}"))
}

/// (row id, MiniGameData id) of every crafting row.
fn craft_rows() -> Vec<(u32, u32)> {
    (activity_portal::load_live(&shipped()).unwrap().iter())
        .filter(|row| CRAFTS.contains(&row.category))
        .map(|row| (row.id, row.content_id))
        .collect()
}

/// A player with every job at its top rank who knows `learned`, with each of `materials`.
fn veteran(learned: BTreeSet<u32>, materials: &[(i32, u32)]) -> Gameplay {
    let mut state = Gameplay::load(release(), None).unwrap().state();
    let profiles = state.profiles.as_mut().unwrap();
    let jobs: Vec<i32> = profiles.experience.keys().copied().collect();
    let known: serde_json::Value =
        serde_json::from_slice(&fs::read(release().join("profiles.json")).unwrap()).unwrap();
    let all = (known["profiles"].as_array().unwrap().iter())
        .map(|job| job["id"].as_i64().unwrap() as i32);
    for job in jobs.into_iter().chain(all) {
        profiles.unlocked.insert(job);
        profiles.experience.insert(job, TOP_XP);
    }
    profiles.active = BRAWLER;
    state.learned_recipes = learned;
    let mut id = (state.inventory.items.iter()).map(|item| item.id).max().unwrap_or(0);
    for &(definition_id, count) in materials {
        id += 1;
        state.inventory.items.push(InventoryItem {
            definition_id,
            tint: 0,
            id,
            count,
            consumed_count: 0,
            stored_count: 0,
            last_cast_time: i64::from(i32::MAX),
            rental: None,
            ability_count: 0,
            activate_enabled: false,
        });
    }
    state.inventory.next_instance_id = Some(i64::from(id) + 1);
    let mut game = Gameplay::load(release(), Some(state)).unwrap();
    // World entry hands a driver their first car.
    game.initialize_world(&character(), 500).unwrap();
    game
}

/// CanPlayerJoin of every listed row.
fn joinable(game: &mut Gameplay) -> BTreeMap<u32, bool> {
    let out = game.handle_in_world(&REFRESH, &character(), 1_000).unwrap();
    (out.replies.iter())
        .filter(|reply| reply.starts_with(&[167, 0, 1, 1]))
        .flat_map(|list| field_battle_fixture::decode_list(list))
        .map(|row| (row.id, row.can_join))
        .collect()
}

fn play(game: &mut Gameplay, row: u32) -> Outcome {
    let mut inner = vec![167, 0, 1, 2];
    inner.extend(row.to_le_bytes());
    inner.extend(0u32.to_le_bytes());
    game.handle_in_world(&inner, &character(), 40_000).unwrap()
}

/// The client names each forging row after its weapon ("Forging: Fast Blast Bow"); these eight
/// recipes had been bound to a sister weapon's row, which left their own rows shut for everyone.
#[test]
fn each_weapon_runs_the_forging_row_the_client_names_after_it() {
    let catalog = recipes();
    for (game, name) in [
        (140, "First Aid Hammer"),
        (143, "Fast Blast Bow"),
        (145, "Field Support Scalpel"),
        (168, "Frenzy Fighter Hammer"),
        (362, "Valiant Guardian Cudgel"),
        (363, "Spirited Protector Axe"),
        (364, "Focus Fire Bow"),
        (367, "Tempest Woven Wand"),
        // The rows the seven had borrowed keep their own weapon.
        (138, "Quick Shot Bow"),
        (164, "Strong Scrapper Hammer"),
        (167, "Stalwart Protector Hammer"),
        (169, "Trauma Support Shockrod"),
        (171, "Intrepid Protector Axe"),
    ] {
        assert_eq!(recipe_of(&catalog, game).name, name, "game {game}");
    }
}

/// Only these two rows are shut for a player who has everything. The lesson is not listed, nor
/// offered as another race's tutorial. Treasure War is the only row of its tile, so it is listed
/// greyed. Play refuses both.
#[test]
fn a_player_with_every_job_and_recipe_finds_only_treasure_war_shut() {
    let all = recipes().records.iter().filter_map(|recipe| recipe.recipe_id).collect();
    let mut game = veteran(all, &[]);
    let live: BTreeSet<u32> =
        activity_portal::load_live(&shipped()).unwrap().iter().map(|row| row.id).collect();
    let listed = joinable(&mut game);
    let shut: Vec<u32> = (listed.iter())
        .filter(|(id, open)| !**open && live.contains(id))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(shut, [TREASURE_WAR]);
    let missing: Vec<u32> = live.into_iter().filter(|id| !listed.contains_key(id)).collect();
    assert_eq!(missing, [RACING_TUTORIAL]);
    let out = game.handle_in_world(&REFRESH, &character(), 1_000).unwrap();
    let rows = out.replies.iter().filter(|reply| reply.starts_with(&[167, 0, 1, 1]));
    for row in rows.flat_map(|list| field_battle_fixture::decode_list(list)) {
        assert_ne!(row.tutorial, RACING_TUTORIAL, "row {} offers a missing lesson", row.id);
    }
    for row in [RACING_TUTORIAL, TREASURE_WAR] {
        assert!(!play(&mut game, row).changed, "row {row} starts nothing");
    }
}

/// The client draws every tile of its `ActivityCategories.txt`. On a page without a row, PLAY! is
/// lit, hides the HUD and sends nothing, so no tile may be empty, whatever this world runs.
#[test]
fn every_tile_of_the_games_window_has_a_row_whatever_the_world_runs() {
    let tiles: BTreeSet<u32> = (10..=24).chain([26]).collect();
    let mut game = veteran(BTreeSet::new(), &[]);
    let out = game.handle_in_world(&REFRESH, &character(), 1_000).unwrap();
    let lists = out.replies.iter().filter(|reply| reply.starts_with(&[167, 0, 1, 1]));
    let shown: BTreeSet<u32> =
        lists.flat_map(|list| field_battle_fixture::decode_list(list)).map(|row| row.category).collect();
    assert!(shown.is_superset(&tiles), "the shipped world shows {shown:?}");

    // Nothing runs: no battles, no card files, the wheel switched off. Then only the wheel.
    let viewer = activity_portal::Viewer {
        combat_job: true,
        level: 20,
        crafts: [20; 3],
        postman: 20,
        jobs: &BTreeSet::new(),
        learned: &BTreeSet::new(),
    };
    let live = activity_portal::load_live(&shipped()).unwrap();
    let wheel = live.iter().find(|row| row.category == 17).unwrap().id;
    for (on, open) in [(None, vec![]), (Some(wheel), vec![wheel])] {
        let world = activity_portal::Catalogue::default().with_live(live.clone(), on, vec![]).unwrap();
        let lists = [world.list_packet(viewer), world.minigame_list_packet(viewer).unwrap()];
        let rows: Vec<_> = lists.iter().flat_map(|list| field_battle_fixture::decode_list(list)).collect();
        assert_eq!(rows.iter().map(|row| row.category).collect::<BTreeSet<_>>(), tiles);
        let joinable: Vec<u32> = rows.iter().filter(|row| row.can_join).map(|row| row.id).collect();
        assert_eq!(joinable, open);
    }
}

/// The garage's activity id is also a Wildwood race's MiniGameData id: both games are kept.
#[test]
fn the_garage_row_opens_for_a_driver_and_starts_the_garage() {
    let mut game = veteran(BTreeSet::new(), &[]);
    assert!(joinable(&mut game)[&GARAGE], "a driver may enter");
    let out = play(&mut game, GARAGE);
    assert!(out.changed, "Play answers with the garage's offer");
    let kind_12 = [12, 0, 0, 0, 0, 0, 0, 0, 1];
    assert!(
        (out.replies.iter()).any(|reply| reply.starts_with(&[41, 0, 114, 0])
            && reply.windows(kind_12.len()).any(|bytes| bytes == kind_12)),
        "the offer is the garage's Kind 12"
    );
    let mut newcomer = Gameplay::load(release(), None).unwrap();
    assert!(!joinable(&mut newcomer)[&GARAGE], "nobody drives without a driving job");
}

/// The gate is the player's: without the recipe the row stays grey, with it the row's own recipe
/// starts from anywhere. Every crafting row, so a missing binding or an unusable recipe shows.
#[test]
fn every_crafting_row_opens_with_its_recipe_and_starts_it() {
    let catalog = recipes();
    let rows = craft_rows();
    assert_eq!(rows.len(), 60, "25 cooking, 30 forging and 5 smelting rows");
    let mut unlearned = veteran(BTreeSet::new(), &[]);
    let known = unlearned.state().learned_recipes; // the starters and the ranks' own
    let grey = joinable(&mut unlearned);
    let (mut all, mut materials) = (BTreeSet::new(), BTreeMap::new());
    for (_, minigame) in &rows {
        let recipe = recipe_of(&catalog, *minigame);
        all.extend(recipe.recipe_id);
        for part in &recipe.ingredients {
            let count: &mut u32 = materials.entry(part.definition_id).or_default();
            *count = part.count.max(*count);
        }
    }
    let materials: Vec<(i32, u32)> = materials.into_iter().collect();
    let mut ready = veteran(all, &materials);
    let open = joinable(&mut ready);
    for (row, minigame) in rows {
        let recipe = recipe_of(&catalog, minigame);
        let starter = known.contains(&recipe.recipe_id.unwrap());
        assert_eq!(grey[&row], starter, "{}: grey until it is learned", recipe.name);
        assert!(open[&row], "{}: row {row} opens", recipe.name);
        let mut game = ready.clone();
        let out = play(&mut game, row);
        let state = game.state();
        let running = [
            state.cooking.filter(|s| s.active.is_some()).and_then(|s| s.active_recipe_key),
            state.forging.filter(|s| s.active.is_some()).and_then(|s| s.active_recipe_key),
            state.smelting.filter(|s| s.active.is_some()).and_then(|s| s.active_recipe_key),
        ];
        assert_eq!(
            running.into_iter().flatten().collect::<Vec<_>>(),
            [recipe.key.clone()],
            "{}: row {row} starts its recipe",
            recipe.name
        );
        let offer = (minigame as i32).to_le_bytes();
        assert!(
            out.replies.iter().any(|r| r.starts_with(&[39, 0]) && r.windows(4).any(|b| b == offer)),
            "{}: the movie is told game {minigame}",
            recipe.name
        );
    }
}

/// No crafting row may ask for a recipe nobody can learn: a pattern is sold, or an open quest
/// pays it, or every character starts with the recipe; a recipe without one is taught by rank or
/// by its quest (`teach_rank_recipes`, `teach_quest_recipes`).
#[test]
fn every_crafting_rows_pattern_can_be_had() {
    fn quest_items(value: &serde_json::Value, into: &mut BTreeSet<i32>) {
        for reward in value["rewards"].as_array().into_iter().flatten() {
            for item in reward["items"].as_array().into_iter().flatten() {
                into.extend(item["definition_id"].as_i64().map(|id| id as i32));
            }
        }
    }
    let read = |path: PathBuf| -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    // The Coin Shop's own two (`event_shops.rs` buys them).
    let mut had = BTreeSet::from([865, 867]);
    for vendor in read(shipped().join("vendors.json"))["vendors"].as_array().unwrap() {
        had.extend((vendor["item_ids"].as_array().unwrap().iter()).map(|id| id.as_i64().unwrap() as i32));
    }
    for file in fs::read_dir(shipped().join("quests")).unwrap() {
        let file = read(file.unwrap().path());
        for quest in file["records"].as_array().into_iter().flatten() {
            if quest["enabled"] == true {
                quest_items(quest, &mut had);
            }
        }
    }
    let known = Gameplay::load(release(), None).unwrap().state().learned_recipes;
    let catalog = recipes();
    let missing: Vec<&str> = (craft_rows().into_iter())
        .map(|(_, game)| recipe_of(&catalog, game))
        .filter(|recipe| {
            recipe.recipe_item_definition_id.is_some_and(|card| !had.contains(&card))
                && !known.contains(&recipe.recipe_id.unwrap())
        })
        .map(|recipe| recipe.name.as_str())
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

/// Enters the starter lot and loads its scene; the pose inside is the lot's own.
fn inside_a_lot() -> (Gameplay, CharacterState) {
    let mut game = Gameplay::load(release(), None).unwrap();
    game.handle_in_world(&[127, 0, 23, 0], &character(), 1_000).unwrap();
    let lot = game.own_house_lots()[0].lot_guid;
    let mut enter = vec![127, 0, 19, 0];
    enter.extend(lot.to_le_bytes());
    enter.extend([0; 5]);
    let entered = game.handle_in_world(&enter, &character(), 2_000).unwrap();
    let scene = entered.scene_zoning.expect("the lot's scene");
    game.initialize_world(&character(), 3_000).unwrap();
    let mut inside = character();
    inside.zone_id = u32::try_from(scene.id).unwrap();
    inside.position = [scene.position[0], scene.position[1], scene.position[2]];
    (game, inside)
}

#[test]
fn realm_exit_leaves_a_house_lot_as_the_ordinary_exit_does() {
    let leave = |inner: &[u8]| -> (Vec<Vec<u8>>, ZoneTransition) {
        let (mut game, inside) = inside_a_lot();
        assert!(game.visiting_house().is_some());
        let out = game.handle_in_world(inner, &inside, 4_000).unwrap();
        assert!(game.visiting_house().is_none() && game.house_return().is_none());
        (out.replies, out.scene_zoning.expect("back to the world"))
    };
    let (removed, scene) = leave(&local_request("realm exit"));
    assert_eq!((removed, scene.clone()), leave(&[127, 0, 10, 0]));
    assert_eq!((scene.id, &scene.position[..3]), (0, &character().position[..]));

    // Outside a lot the command stays the encounters' own and moves nobody.
    let mut game = Gameplay::load(release(), None).unwrap();
    let out = game.handle_in_world(&local_request("Realm Exit"), &character(), 1_000).unwrap();
    assert!(out.scene_zoning.is_none() && out.zoning.is_none());
}

/// The window hides the HUD and blocks the world's clicks before it asks. An answer that starts no
/// game gives both back, last; one that starts a game does not, or the HUD would lie over it.
#[test]
fn a_play_that_starts_nothing_gives_the_hud_back() {
    fn gives_back(out: &Outcome) -> bool {
        let unblock = osfr_tools::base_ui::execute_script("ClickBlocker.Hide", &[]).unwrap();
        let hud = vec![26, 0, 29, 0];
        // Packets that follow any answer (lists, markers) may come after the pair.
        out.replies.windows(2).any(|pair| *pair == [unblock.clone(), hud.clone()])
    }
    fn says_something(out: &Outcome) -> bool {
        (out.replies.iter()).any(|r| r.starts_with(&[15, 0, 3, 0]) || r.starts_with(&[147, 0, 2]))
    }
    let catalog = recipes();
    let all: BTreeSet<u32> = catalog.records.iter().filter_map(|r| r.recipe_id).collect();
    let crafts: BTreeMap<u32, u32> = craft_rows().into_iter().collect();
    let mut materials: BTreeMap<i32, u32> = BTreeMap::new();
    for minigame in crafts.values() {
        for part in &recipe_of(&catalog, *minigame).ingredients {
            let count = materials.entry(part.definition_id).or_default();
            *count = part.count.max(*count);
        }
    }
    let materials: Vec<(i32, u32)> = materials.into_iter().collect();
    let category: BTreeMap<u32, u32> = (activity_portal::load_live(&shipped()).unwrap().iter())
        .map(|row| (row.id, row.category))
        .collect();

    // Everything, first without ingredients (the crafting rows are refused), then with them. Each
    // row on its own copy.
    let mut listed = BTreeSet::new();
    let mut started = BTreeSet::new();
    for stock in [&[][..], &materials] {
        let mut player = veteran(all.clone(), stock);
        let rows = joinable(&mut player);
        for &row in rows.keys().chain(&[0, RACING_TUTORIAL, TREASURE_WAR, u32::MAX]) {
            let mut game = player.clone();
            let out = play(&mut game, row);
            let starts = out.zoning.is_some()
                || out.scene_zoning.is_some()
                || (out.replies.iter())
                    .any(|r| r.starts_with(&[39, 0, 16]) || r.starts_with(&[41, 0, 114, 0]));
            assert_eq!(gives_back(&out), !starts, "row {row}: {:?}", out.replies);
            assert!(starts || says_something(&out), "row {row} is refused without a word");
            if crafts.contains_key(&row) {
                assert_eq!(starts, !stock.is_empty(), "crafting row {row}");
            }
            if let (true, Some(&category)) = (rows.contains_key(&row), category.get(&row)) {
                listed.insert(category);
                if starts {
                    started.insert(category);
                }
            }
            // Whatever runs now, the next Play is refused, and that gives the HUD back too.
            if starts {
                let busy = play(&mut game, row);
                assert!(!busy.changed && gives_back(&busy), "row {row}, a second time");
            }
        }
    }
    // Only the tile of the closed Treasure War (26) has no row that starts.
    let never: Vec<u32> = listed.difference(&started).copied().collect();
    assert_eq!(never, [26], "categories without a row that starts");
}
