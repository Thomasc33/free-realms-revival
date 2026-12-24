//! Placement gates shared with Studio. These read shipped files, not an audit snapshot.

#[path = "support/json.rs"]
mod json;
#[path = "support/node_content.rs"]
mod node_content;

use osfr_tools::{placement, terrain::Terrain};
use serde_json::{Value, json};
use std::collections::HashMap;

#[test]
fn shipped_placements_are_consistent_and_the_tournament_uses_the_scene_board() {
    let root = node_content::content_dir();
    let files: HashMap<_, _> = placement::FILES
        .into_iter()
        .map(|file| (file, json::read(&root.join(file))))
        .collect();
    let mut errors = placement::errors(|name| files.get(name));
    // Quest props that share a site on purpose: all but the first pair show one after the other;
    // Tommy's research and the artifact belong to two quests, and each goes once it is taken.
    let shared = [(100654, 100459), (100422, 100419), (100423, 100420), (100424, 100421), (100850, 100849)];
    errors.retain(|e| {
        !shared.iter().any(|(later, first)| {
            e.message.starts_with(&format!("spawn {later} ("))
                && e.message.contains(&format!("coincides with spawn {first} ("))
        })
    });
    assert!(errors.is_empty(), "{errors:#?}");
    let quest = &files[placement::QUEST];
    let mut boards = quest["spawns"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["pool_key"] == "quest-tournament-board");
    let board = boards.next().expect("the tournament board");
    assert_eq!(board["id"], 321);
    assert_eq!(board["terrain_object_id"], 1254770132);
    assert!(
        boards.next().is_none(),
        "do not add clones of the scene board"
    );

    // The road graph ships with every checkout. Floor advice additionally uses
    // the local survey when available; neither estimate is a rejection rule.
    let roads = json::read(&root.join(osfr_tools::road_graph::CONTENT_FILE));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../lab/terrain");
    let terrain = if dir.join("zone_0.hgt").is_file() {
        Terrain::load(&dir).expect("the installed terrain bake loads")
    } else {
        Terrain::default()
    };
    for p in placement::warnings(quest, &roads, &terrain, |_, _, _| true) {
        eprintln!("warning: {}{}: {}", p.file, p.pointer, p.message);
    }
}

fn sites() -> Value {
    json!({
        "node_types": [
            {"key":"wood", "model_id":156, "scale":0.41, "placement_y_offset":0},
            {"key":"card", "model_id":2, "scale":1, "placement_y_offset":1}
        ],
        "pools": [
            {"key":"logs", "node_type":"wood", "max_active_nodes":1, "zone_definition_id":1},
            {"key":"cards", "node_type":"card", "max_active_nodes":1, "zone_definition_id":1}
        ],
        "spawns": [
            {"id":10, "pool_key":"logs", "zone_definition_id":1, "position":[0,5,0]},
            {"id":11, "pool_key":"cards", "zone_definition_id":1, "position":[0,5,0]}
        ]
    })
}

fn problems(q: &Value) -> Vec<placement::Problem> {
    placement::errors(|name| (name == placement::QUEST).then_some(q))
}

#[test]
fn shared_origins_use_final_actor_height_and_runtime_precision_across_pools() {
    let mut q = sites();
    assert!(problems(&q).is_empty(), "vertically separate sites");
    q["spawns"][1]["position"] = json!([-0.0, 4.00000001, 0]);
    let errors = problems(&q);
    assert_eq!(errors[0].pointer, "/spawns/1/position");
    assert!(errors[0].message.contains("spawn 10 (logs)"));
    q["spawns"][1]["pool_key"] = json!("logs");
    q["spawns"][1]["position"] = json!([0, 5, 0]);
    assert!(
        problems(&q)
            .iter()
            .any(|e| e.pointer == "/spawns/1/position")
    );
}

#[test]
fn a_terrain_model_cannot_change_a_free_standing_pickup() {
    let mut q = sites();
    q["spawns"][0]["terrain_model_id"] = json!(197);
    assert_eq!(problems(&q)[0].pointer, "/spawns/0/terrain_model_id");
    q["spawns"][0]["terrain_object_id"] = json!(1254776850);
    assert!(problems(&q).is_empty());
    for id in [0, -1, 2147483648i64] {
        q["spawns"][0]["terrain_model_id"] = json!(id);
        assert_eq!(problems(&q)[0].pointer, "/spawns/0/terrain_model_id");
    }
}

#[test]
fn a_binding_is_one_real_signed_id_across_open_world_files() {
    let mut q = sites();
    q["node_types"][0]["model_id"] = json!(3915);
    let field = "/spawns/0/terrain_object_id";
    assert_eq!(problems(&q)[0].pointer, field);
    for bad in [
        json!(0),
        json!(1.5),
        json!("17"),
        json!(2147483648_u64),
        json!(-2147483649_i64),
    ] {
        q["spawns"][0]["terrain_object_id"] = bad;
        assert_eq!(problems(&q)[0].pointer, field);
    }
    q["spawns"][0]["terrain_object_id"] = json!(-17);
    assert!(problems(&q).is_empty());
    let actors = json!({"records":[{"terrain_object_id":-17}]});
    let errors = placement::errors(|name| match name {
        placement::QUEST => Some(&q),
        "npc_spawns_extra.json" => Some(&actors),
        _ => None,
    });
    assert_eq!(errors[0].pointer, "/records/0/terrain_object_id");
    assert!(errors[0].message.contains("quest_nodes.json/spawns/0"));
}

#[test]
fn scene_scale_is_exempt_only_when_every_pool_uses_bound_sites() {
    let mut q = sites();
    q["node_types"][0]["model_id"] = json!(110);
    q["node_types"][0]["scale"] = json!(1);
    q["spawns"][0]["terrain_object_id"] = json!(40);
    assert!(problems(&q).is_empty());
    q["pools"][1]["node_type"] = json!("wood");
    q["spawns"][1]["position"] = json!([4, 5, 0]);
    assert_eq!(problems(&q)[0].pointer, "/node_types/0/scale");
    q["spawns"][1]["terrain_object_id"] = json!(-19);
    assert!(problems(&q).is_empty());
}

#[test]
fn oversized_substitutes_and_broken_pool_links_identify_the_field() {
    let mut q = sites();
    for (model, limit) in [(156, 0.41), (110, 0.45), (4022, 0.50)] {
        q["node_types"][0]["model_id"] = json!(model);
        q["node_types"][0]["scale"] = json!(limit);
        assert!(problems(&q).is_empty());
        q["node_types"][0]["scale"] = json!(limit + 0.001);
        assert_eq!(problems(&q)[0].pointer, "/node_types/0/scale");
    }
    let mut q = sites();
    q["spawns"][0]["pool_key"] = json!("missing");
    q["spawns"][1]["live_event"] = json!("misspelled");
    q["pools"][1]["max_active_nodes"] = json!(2);
    let errors = problems(&q);
    for ptr in [
        "/spawns/0/pool_key",
        "/spawns/1/live_event",
        "/pools/0/max_active_nodes",
        "/pools/1/max_active_nodes",
    ] {
        assert!(
            errors.iter().any(|e| e.pointer == ptr),
            "missing {ptr}: {errors:?}"
        );
    }
}

#[test]
fn route_warning_interpolates_the_edge_and_ignores_a_different_level() {
    let mut q = sites();
    let graph = json!({"nodes":[[0,-20,0,0,[1]],[1,20,10,0,[0]]]});
    q["spawns"][0]["position"] = json!([0, 5, 0.75]);
    q["spawns"][1]["position"] = json!([0, 6, 0.1]);
    assert!(problems(&q).is_empty());
    let warnings = placement::warnings(&q, &graph, &Terrain::default(), |_, _, _| true);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].pointer, "/spawns/0/position");
    assert!(warnings[0].message.contains("0.75 m"));
}
