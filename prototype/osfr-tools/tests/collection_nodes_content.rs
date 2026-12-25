//! T523: the community collection-node data is imported whole and agrees with the collection
//! catalogue (T447). T524: the gameplay node loader reads it as the third node kind.

use osfr_tools::{
    collection_catalogue::CollectionCatalogueContent,
    harvest_nodes::{GatheringNodes, HarvestNodesContent, NodeChange, NodePresentation},
};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const FILE: &str = "collection_nodes.json";
/// The node loader's cap (`harvest_nodes.rs`, 4 MiB since L1202).
const MAX_FILE_BYTES: u64 = 1 << 22;
static NEXT: AtomicU64 = AtomicU64::new(0);

fn content_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

fn data_file(name: &str) -> PathBuf {
    content_dir().join(name)
}

/// What a type at the captured template's 1.0 scale and no alias draws.
fn template_presentation() -> NodePresentation {
    NodePresentation {
        scale: Some(1.0),
        ..NodePresentation::default()
    }
}

fn load() -> HarvestNodesContent {
    HarvestNodesContent::load_from(data_file(FILE)).expect("collection nodes load")
}

fn type_keys(content: &HarvestNodesContent) -> BTreeSet<&str> {
    content
        .node_types
        .iter()
        .map(|node_type| node_type.key.as_str())
        .collect()
}

fn pool_keys(content: &HarvestNodesContent) -> BTreeSet<&str> {
    content.pools.iter().map(|pool| pool.key.as_str()).collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "osfr-collection-nodes-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn collection_nodes_load_with_distinct_ids_and_content_zones() {
    let size = fs::metadata(data_file(FILE)).unwrap().len();
    assert!(size < MAX_FILE_BYTES, "collection nodes are {size} bytes");
    let content = load();
    assert_eq!(content.schema_version, 1);
    assert!(!content.spawns.is_empty());
    assert_eq!(type_keys(&content).len(), content.node_types.len());
    assert_eq!(pool_keys(&content).len(), content.pools.len());
    let ids: BTreeSet<u32> = content.spawns.iter().map(|spawn| spawn.id).collect();
    assert_eq!(ids.len(), content.spawns.len());
    for pool in &content.pools {
        assert_eq!(pool.game_id.is_some(), pool.zone_definition_id > 1);
    }
    for spawn in &content.spawns {
        assert_ne!(spawn.zone_definition_id, 0, "use the content zone, not runtime zone zero");
        assert!(
            spawn.position.iter().all(|value| value.is_finite()),
            "spawn {} position",
            spawn.id
        );
        assert!(spawn.heading.is_finite(), "spawn {} heading", spawn.id);
    }
}

#[test]
fn pools_reference_types_and_spawns_fit_the_caps_and_respawn_policy() {
    let content = load();
    let types = type_keys(&content);
    let mut pools = HashMap::new();
    for pool in &content.pools {
        assert!(
            types.contains(pool.node_type.as_str()),
            "{} names an unknown type",
            pool.key
        );
        assert!(pools.insert(pool.key.as_str(), pool).is_none());
        assert!(pool.max_active_nodes > 0, "{} max", pool.key);
        if pool.game_id.is_some() {
            assert_eq!(pool.respawn_seconds, 0, "{} regrows inside the fight", pool.key);
            assert!(pool.drop_table.is_empty(), "job alternatives own the drops");
        } else {
            let rare = pool.node_type.starts_with("rare-");
            assert_eq!(pool.respawn_seconds, if rare { 300 } else { 60 }, "{} respawn", pool.key);
        }
        assert!(
            pool.drop_table.iter().all(|drop| drop.weight > 0),
            "{} drop weight",
            pool.key
        );
    }
    for spawn in &content.spawns {
        let pool = pools
            .get(spawn.pool_key.as_str())
            .unwrap_or_else(|| panic!("spawn {} names an unknown pool", spawn.id));
        assert_eq!(spawn.zone_definition_id, pool.zone_definition_id);
    }
    // A job's own finds come in the kinds its sources name, not always in both.
    let one_job: BTreeSet<_> = (content.node_types.iter())
        .filter(|kind| kind.only_job.is_some())
        .map(|kind| kind.key.as_str())
        .collect();
    for pool in (content.pools.iter())
        .filter(|pool| pool.game_id.is_none() && !one_job.contains(pool.node_type.as_str()))
    {
        let pair = pool.key.strip_suffix("-rare").map(str::to_owned)
            .unwrap_or_else(|| format!("{}-rare", pool.key));
        assert!(pools.contains_key(pair.as_str()), "{} lacks its common/rare pair", pool.key);
    }

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for spawn in &content.spawns {
        *counts.entry(spawn.pool_key.as_str()).or_default() += 1;
    }
    for pool in &content.pools {
        let count = counts.get(pool.key.as_str()).copied().unwrap_or(0);
        assert!(count > 0, "{} has no spawns", pool.key);
        assert!(
            pool.max_active_nodes as usize <= count,
            "{} cap {} over {count} spawns",
            pool.key,
            pool.max_active_nodes
        );
    }
}

#[test]
fn data_canary_central_flowers_and_the_sanctuary_only_fields() {
    let content = load();
    let pool = content
        .pools
        .iter()
        .find(|pool| pool.key == "sanctuary-central-flowers")
        .expect("central flowers pool");
    assert_eq!(pool.node_type, "flowers");
    assert_eq!(pool.max_active_nodes, 22);
    assert_eq!(pool.respawn_seconds, 60);
    assert_eq!(
        content
            .spawns
            .iter()
            .filter(|spawn| spawn.pool_key == pool.key)
            .count(),
        111
    );

    let find = |key: &str| {
        content
            .node_types
            .iter()
            .find(|node_type| node_type.key == key)
            .unwrap_or_else(|| panic!("{key} type"))
    };
    let water = find("sparkling-water");
    assert_eq!(water.model_id, 271);
    assert_eq!(water.composite_effect_id, 15381);
    assert_eq!(water.extra_composite_effect_ids, vec![5742]);
    let rare_water = find("rare-sparkling-water");
    assert_eq!(rare_water.composite_effect_id, 15382);
    assert_eq!(rare_water.extra_composite_effect_ids, vec![5740]);
    let rare = find("rare-flowers");
    assert_eq!(rare.model_id, 670);
    assert_eq!(rare.sub_text_name_id, Some(-2118222202));
    assert_eq!(find("flowers").sub_text_name_id, None);
}

#[test]
fn every_drop_item_resolves_to_one_entry_or_is_a_listed_gap() {
    let content = load();
    let catalogue = CollectionCatalogueContent::load(&content_dir())
        .expect("catalogue load")
        .expect("collection catalogue file");
    let rows = content.pools.iter().flat_map(|pool| &pool.drop_table)
        .chain(content.node_types.iter().flat_map(|ty| ty.job_materials.values())
            .flat_map(|job| &job.drop_table));
    let drops: BTreeSet<u32> = rows.clone().map(|drop| drop.item_definition_id)
        .filter(|item| *item != 0)
        .collect();
    assert!(!drops.is_empty());
    // A row that names its entry (item 0 where the entry has no item) names a real one, and an
    // item it carries is that entry's own.
    for drop in rows {
        let Some(entry) = drop.collection_entry_id else {
            assert_ne!(
                drop.item_definition_id, 0,
                "a row with neither item nor entry"
            );
            continue;
        };
        let (row, _) = catalogue
            .entry(entry)
            .expect("a drop names a catalogue entry");
        if drop.item_definition_id != 0 {
            assert_eq!(row.item_definition_id, Some(drop.item_definition_id as i32));
        }
    }
    let expected: Vec<u32> = drops
        .iter()
        .copied()
        .filter(|item| catalogue.entry_for_item(*item as i32).is_none())
        .collect();
    assert_eq!(content.gaps.drop_items_without_entry, expected);
    let gaps: BTreeSet<u32> = content
        .gaps
        .drop_items_without_entry
        .iter()
        .copied()
        .collect();
    assert_eq!(gaps.len(), content.gaps.drop_items_without_entry.len());
    assert!(gaps.is_subset(&drops));
    for item in &drops {
        assert_eq!(
            catalogue.entry_for_item(*item as i32).is_some(),
            !gaps.contains(item),
            "drop item {item}"
        );
    }
}

#[test]
fn materials_exclude_other_jobs_and_collection_completion_rewards() {
    let content = load();
    let catalogue = CollectionCatalogueContent::load(&content_dir()).unwrap().unwrap();
    for (job, story) in [(2, 196), (11, 199), (12, 231), (32, 213), (35, 216), (43, 225)] {
        for (key, sets) in [("common-materials", story..=story + 1), ("rare-materials", story + 2..=story + 2)] {
            let ty = content.node_types.iter().find(|ty| ty.key == key).unwrap();
            let pool = &ty.job_materials[&job].drop_table;
            let expected: BTreeSet<_> = sets.flat_map(|set| {
                let chained = catalogue.chain_entries(set - 1);
                catalogue.collection(set).unwrap().entries.iter()
                    .filter(move |entry| !chained.contains(&entry.id))
                    .map(|entry| entry.id)
            }).collect();
            let drops: BTreeSet<_> = pool.iter().map(|drop| drop.collection_entry_id
                .or_else(|| catalogue.entry_for_item(drop.item_definition_id as i32)).unwrap()).collect();
            assert_eq!(pool.len(), expected.len(), "duplicate or missing {key} for {job}");
            assert_eq!(drops, expected, "wrong {key} for {job}");
        }
    }
}

#[test]
fn legacy_mushroom_and_mining_files_still_load_with_the_new_fields_defaulted() {
    let harvest = HarvestNodesContent::load_from(data_file("harvest_nodes.json")).unwrap();
    assert_eq!(
        (
            harvest.node_types.len(),
            harvest.pools.len(),
            harvest.spawns.len()
        ),
        // T553: the two mushroom types, their two pools and 76 spawns, plus the farm-plot
        // type, its three regional pools and 13 plots; C10: three more farms' pools and their
        // 15 bushels.
        (3, 8, 104)
    );
    assert!(harvest.gaps.drop_items_without_entry.is_empty());
    assert!(
        harvest
            .node_types
            .iter()
            .all(|row| row.extra_composite_effect_ids.is_empty()
                && row.sub_text_name_id.is_none()
                // The plots are paid by the Harvesting board, not a node table.
                && row.drop_table.is_empty() == (row.key == "farm-plot"))
    );
    assert!(harvest.pools.iter().all(|pool| pool.drop_table.is_empty()));

    let mining = HarvestNodesContent::load_from(data_file("mining_nodes.json")).unwrap();
    // A new region must not displace a legacy mine or leave a board without a vein.
    for key in [
        "copper-vein", "snowhill-copper-vein", "rich-copper-vein", "rich-tin-vein",
        "rich-iron-vein", "rich-silver-vein", "rich-gold-vein",
    ] {
        let pool = mining.pools.iter().find(|pool| pool.node_type == key).expect(key);
        assert!(mining.spawns.iter().any(|spawn| spawn.pool_key == pool.key), "{key}");
    }
    let copper = mining
        .node_types
        .iter()
        .find(|row| row.key == "copper-vein")
        .expect("the reconstructed copper-vein type");
    assert_eq!(copper.model_id, 259);
    assert!(copper.drop_table.is_empty());
    // T547: the client's own Snowhill vein type beside it.
    let vein = mining
        .node_types
        .iter()
        .find(|row| row.key == "snowhill-copper-vein")
        .expect("the T547 vein type");
    assert_eq!((vein.name.as_str(), vein.model_id), ("Copper Vein", 4019));
    assert_eq!(vein.scale, 0.5);
    assert_eq!(vein.texture_alias.as_deref(), Some("Copper"));
    assert_eq!(vein.cursor_id, 20);
    assert!(vein.drop_table.is_empty());
    assert!(mining.pools.iter().all(|pool| pool.drop_table.is_empty()));
}

#[test]
fn the_gathering_loader_reads_collection_nodes() {
    let dir = TempDir::new();
    fs::copy(data_file(FILE), dir.0.join(FILE)).unwrap();
    let nodes = GatheringNodes::load(&dir.0)
        .unwrap()
        .expect("T524 loads collection_nodes.json as sparkling nodes");
    let actors: Vec<_> = nodes
        .actors()
        .filter(|a| nodes.is_collect(a.guid))
        .collect();
    let content = load();
    let expected: usize = content
        .pools
        .iter()
        .map(|pool| pool.max_active_nodes as usize)
        .sum();
    assert_eq!(
        actors.len(),
        expected,
        "one placed actor per active pool slot"
    );
    assert!(
        actors
            .iter()
            .all(|a| a.presentation.composite_effect_id.is_some_and(|id| id != 0)),
        "every collection type sparkles"
    );
    // T524 review: the full AddNpc presentation is the collection kind's; a mining or quest
    // actor keeps the captured effect fields. Chef mushrooms sparkle with a Harvesting marker.
    // T547: every type sends its own scale (1.0 is the template's); the Snowhill vein type adds
    // its 0.5 scale and recolour alias.
    let dir = TempDir::new();
    fs::copy(
        data_file("quest_nodes.json"),
        dir.0.join("quest_nodes.json"),
    )
    .unwrap();
    let nodes = GatheringNodes::load(&dir.0)
        .unwrap()
        .expect("the quest node file");
    // Quest props only show effects where a pre-pickup loop is evidenced.
    let quests = HarvestNodesContent::load_from(data_file("quest_nodes.json")).unwrap();
    let types: HashMap<_, _> = quests.node_types.iter().map(|t| (&t.key, t)).collect();
    let pools: HashMap<_, _> = quests.pools.iter().map(|p| (&p.key, types[&p.node_type])).collect();
    let sites: HashMap<_, _> = quests.spawns.iter().map(|s| (s.id, s)).collect();
    for actor in nodes.actors() {
        let site = sites[&(actor.guid as u32)];
        let kind = pools[&site.pool_key];
        assert_eq!(
            actor.presentation,
            NodePresentation {
                prone: matches!(kind.key.as_str(), "quest-wounded-chugawug-q3090032" | "quest-injured-bixie-q3090002")
                    || kind.key.starts_with("quest-vale-private-"),
                notifications: kind.notifications.clone(),
                name_id: site.appearance.as_ref().map(|body| body.name_id).or(kind.name_id),
                hide_nameplate: kind.hide_nameplate,
                prompt_radius: (kind.interact_range < 7).then_some(kind.interact_range),
                cursor: actor.presentation.cursor.clone(),
                scale: Some(kind.scale),
                texture_alias: kind.texture_alias.clone(),
                tint_alias: kind.tint_alias.clone(),
                composite_effect_id: kind.show_pickup_effect.then_some(kind.composite_effect_id),
                terrain_object_id: site.terrain_object_id,
                ..NodePresentation::default()
            },
            "quest prop {}", actor.name
        );
    }
    assert!(
        nodes.actors().all(|actor| actor.presentation.cursor.is_some()),
        "every quest pick-up is clickable"
    );
    assert!(
        nodes.actors().any(|actor| actor.presentation.name_id.is_some()),
        "the wiki pick-ups are drawn named"
    );
    let dir = TempDir::new();
    fs::copy(
        data_file("mining_nodes.json"),
        dir.0.join("mining_nodes.json"),
    )
    .unwrap();
    let nodes = GatheringNodes::load(&dir.0)
        .unwrap()
        .expect("the mining node file");
    let mut sunstone = BTreeSet::new();
    for actor in nodes.actors() {
        let presentation = &actor.presentation;
        assert!(
            presentation.composite_effect_id.is_none()
                && presentation.interact_range.is_none()
                && presentation.sub_text_name_id.is_none()
                && presentation.extra_composite_effect_id.is_none(),
            "a mining actor changed an AddNpc field T524 pinned"
        );
        if actor.model_id == 4019 {
            assert_eq!(
                (presentation.scale, presentation.texture_alias.as_deref()),
                (Some(0.5), Some("Copper")),
                "the vein type's own scale and texture"
            );
        } else if actor.model_id == 4022 {
            // Both grades share a model. The visible name and compass marker must
            // distinguish the board the player will actually open.
            let name = match nodes.game_id(actor.guid) {
                Some(335) => 7555,
                Some(336) => 7560,
                other => panic!("Sunstone vein opens the wrong board: {other:?}"),
            };
            assert_eq!(presentation.name_id, Some(name));
            assert_eq!(presentation.cursor.as_ref().map(|c| c.id), Some(20));
            assert!(presentation.notifications.iter().any(|n| n.image_id == 161 && n.name_id == name));
            sunstone.insert(name);
        } else if [4020, 4018, 4021, 4015, 4016].contains(&actor.model_id) {
            // P-quest-games: the rich veins draw the client's regional vein models at the copper
            // veins' scale; only the Snowhill mine copper (4020) carries the copper texture alias.
            assert_eq!(
                (presentation.scale, presentation.texture_alias.as_deref()),
                (
                    Some(0.5),
                    (actor.model_id == 4020).then_some("Copper")
                ),
                "a rich vein type's own scale and texture"
            );
        } else {
            // The old copper type also names its ore and carries the Mining category.
            // gather 2: and the veins' mining cursor (20), so the client can click it.
            let mut fields = presentation.clone();
            let pick = std::mem::take(&mut fields.notifications);
            assert_eq!(fields.name_id.take(), Some(7228), "Copper Vein");
            let cursor = fields.cursor.take();
            assert_eq!(
                fields,
                template_presentation(),
                "the old copper type keeps the captured template fields"
            );
            assert_eq!(cursor.map(|cursor| cursor.id), Some(20), "the veins' cursor");
            assert!(
                pick.iter().any(|row| row.image_id == 161),
                "the old copper type shows Mining"
            );
        }
    }
    assert_eq!(sunstone, BTreeSet::from([7555, 7560]), "both Sunstone grades must spawn");
    let dir = TempDir::new();
    fs::copy(
        data_file("harvest_nodes.json"),
        dir.0.join("harvest_nodes.json"),
    )
    .unwrap();
    let harvest = GatheringNodes::load(&dir.0)
        .unwrap()
        .expect("mushroom nodes");
    assert!(harvest.actors().all(|actor| {
        // The mushrooms sparkle; the plots (model 274, T553) send effect 0.
        actor
            .presentation
            .composite_effect_id
            .is_some_and(|id| (id != 0) == (actor.model_id != 274))
            && actor.presentation.interact_range.is_none()
            && actor.presentation.sub_text_name_id.is_none()
            && actor.presentation.extra_composite_effect_id.is_none()
            && actor.companion_guid().is_none()
    }));
    // Control: an empty directory still places nothing.
    let empty = TempDir::new();
    assert!(GatheringNodes::load(&empty.0).unwrap().is_none());
}

/// An imported row, a fan wiki's line, or a marked guess.
fn is_sourced(tag: Option<&str>) -> bool {
    tag.is_some_and(|tag| ["sanctuary@10f129e:", "wiki:", "(R) "].iter().any(|from| tag.starts_with(from)))
}

/// Mail supplies, kart, derby and soccer materials lie in the open world for one job only.
#[test]
fn a_find_for_one_job_shows_only_to_that_job() {
    let dir = TempDir::new();
    fs::copy(data_file(FILE), dir.0.join(FILE)).unwrap();
    let mut nodes = GatheringNodes::load(&dir.0).unwrap().unwrap();
    let mut now = 0;
    let mut shown = BTreeSet::new();
    let mut look = |nodes: &mut GatheringNodes, job| {
        nodes.set_job(job);
        now += 1_000;
        for change in nodes.sync(now, false) {
            match change {
                NodeChange::Show(actor) => assert!(shown.insert(actor.guid)),
                NodeChange::Hide { guid, .. } => assert!(shown.remove(&guid)),
            }
        }
        shown.clone()
    };
    let everybody = look(&mut nodes, None);
    let content = load();
    for (job, pools) in [
        (4, &["post-offices", "mailboxes-rare"][..]),
        (48, &["race-tracks-kart", "race-tracks-kart-rare"]),
        (49, &["race-tracks-derby-rare"]),
        (52, &["soccer-field"]),
    ] {
        let own = look(&mut nodes, Some(job));
        let expected = (content.pools.iter())
            .filter(|pool| pools.contains(&pool.key.as_str()))
            .map(|pool| pool.max_active_nodes as usize)
            .sum::<usize>();
        assert!(expected > 0 && everybody.is_subset(&own));
        let finds: Vec<_> = own.difference(&everybody).copied().collect();
        assert_eq!(finds.len(), expected, "job {job}");
        // Another job neither sees nor gets them.
        assert_eq!(look(&mut nodes, Some(1)), everybody);
        let at = nodes.actors().find(|actor| actor.guid == finds[0]).unwrap().position;
        assert!(nodes.admit_collect(finds[0], 0, at, false).is_err());
    }
}

#[test]
fn provenance_and_policy_tags_are_present() {
    let content = load();
    let revision = content.provenance.get("source_repository").unwrap();
    assert!(revision.contains("10f129e7f3e2094304d20ccee6e3f7136a5e889d"));
    assert!(content.provenance.get("license").unwrap().contains("AGPL"));
    for pool in &content.pools {
        if pool.game_id.is_some() {
            assert!(pool.source_tag.as_deref().is_some_and(|tag| tag.starts_with("video:")));
            continue;
        }
        assert!(is_sourced(pool.source_tag.as_deref()));
        assert_eq!(
            pool.source_tags.get("max_active_nodes").map(String::as_str),
            Some("community_policy_R")
        );
        assert_eq!(
            pool.source_tags.get("respawn_seconds").map(String::as_str),
            Some("community_policy_R")
        );
        for drop in &pool.drop_table {
            assert_eq!(
                drop.source_tags.get("weight").map(String::as_str),
                Some("community_policy_R")
            );
        }
    }
    for spawn in &content.spawns {
        if spawn.zone_definition_id != 1 {
            assert!(spawn.source_tag.as_deref().is_some_and(|tag| tag.starts_with("video:")));
            assert!(spawn.source_tags["position"].starts_with("(R) "));
            assert!(spawn.source_tags["heading"].starts_with("(R) "));
            continue;
        }
        assert!(is_sourced(spawn.source_tag.as_deref()));
        let position = &spawn.source_tags["position"];
        assert!(
            position == "community_policy_R" || position.starts_with("(R) ") && position.len() > 4,
            "spawn {} must identify its imported or reconstructed position", spawn.id
        );
        assert_eq!(
            spawn.source_tags.get("heading").map(String::as_str),
            Some("community_policy_R")
        );
    }
}
