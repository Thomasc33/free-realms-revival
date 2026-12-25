//! The big parts of a content folder every login shares (`content_cache`), built once in the
//! order one session's load needs them.
use super::*;
use crate::{
    content_cache,
    encounter::EncounterTemplate,
    harvest_nodes::GatheringNodes,
    npc_ambient::NpcAmbient,
    recipe_book::WorldStationRule,
    world::NpcVisibility,
};

/// The opening campaign and the fights, without any save.
pub(super) struct Campaign {
    pub(super) opening: OpeningEngine,
    pub(super) encounter: EncounterTemplate,
    pub(super) world: OpeningWorld,
    pub(super) journal: OpeningJournal,
    pub(super) abilities: OpeningAbilities,
}

pub(super) fn campaign(directory: &Path, npc_content: &Path) -> io::Result<Arc<Campaign>> {
    content_cache::cloned(directory, "campaign", || {
        let opening = OpeningEngine::load_content(directory)?;
        let mut encounter = EncounterTemplate::load(directory)?;
        let world = OpeningWorld::load(directory)?;
        let journal = OpeningJournal::load(directory)?;
        let mut abilities = OpeningAbilities::load(directory)?;
        // Overworld enemies replace their passive Legacy copies (same GUIDs).
        let engine = &mut encounter.engine;
        let behaviours = npc_content.join("behaviours.json");
        if npc_content != directory && behaviours.is_file() {
            engine.load_behaviours(&behaviours)?;
        }
        let path = npc_content.join("field_enemies.json");
        if path.is_file() {
            engine.load_field_enemies(&path)?;
            engine.load_field_camps(npc_content)?;
            engine.load_realm_enemies(npc_content)?;
        }
        // W158: combat power-up drop tables (slice 1 data, slice 2 drops).
        let power_ups = npc_content.join("power_ups.json");
        if power_ups.is_file() {
            engine.load_power_ups(&power_ups)?;
        }
        let job_abilities = npc_content.join("job_abilities.json");
        if job_abilities.is_file() {
            abilities.load_job_abilities(&job_abilities)?;
        }
        let battles = npc_content.join("field_battles.json");
        if battles.is_file() {
            engine.load_field_battles(&battles)?;
            engine.load_object_links(npc_content)?;
        }
        Ok(Arc::new(Campaign { opening, encounter, world, journal, abilities }))
    })
}

/// The world's NPCs before a player's own changes (collected coins, picked nodes).
pub(super) struct Population {
    pub(super) visibility: Option<NpcVisibility>,
    /// (opening actor, the world NPC on its spot): `opening_world::world_twins`.
    pub(super) twins: Vec<(u64, u64)>,
    pub(super) nodes: Option<GatheringNodes>,
    pub(super) station_rules: Vec<WorldStationRule>,
    /// Every shown content actor, and the idle life laid over them.
    actors: Vec<(u64, u32, [f32; 3])>,
    ambient: Option<Arc<NpcAmbient>>,
}

pub(super) fn population(
    directory: &Path,
    npc_content: &Path,
    campaign: Option<&Campaign>,
) -> io::Result<Arc<Population>> {
    content_cache::cloned(directory, "population", || {
        let mut visibility = if npc_content.join("npc_spawns_extra.json").is_file()
            && npc_content.join("npcs").is_dir()
        {
            Some(NpcVisibility::load_in_season(npc_content)?)
        } else {
            None
        };
        let mut twins = Vec::new();
        if let Some(view) = &mut visibility {
            // The private escort owns both the home and the valley representation.
            view.exclude_actor_guids([harley::HARLEY]);
            if let Some(campaign) = campaign {
                twins = crate::opening_world::world_twins(&campaign.opening, view);
                let engine = &campaign.encounter.engine;
                view.exclude_actor_guids(engine.field_guids());
                if npc_content.join("field_battles.json").is_file() {
                    view.add_battle_spawners(engine);
                }
            }
        }
        let actors: Vec<_> =
            visibility.iter().flat_map(|view| view.ambient_actors()).collect();
        let ambient = ambient_over(npc_content, &actors, visibility.as_ref())?;
        let mut nodes = GatheringNodes::load(npc_content)?;
        if let (Some(nodes), Some(view)) = (nodes.as_mut(), visibility.as_mut()) {
            apply_node_changes(view, nodes.sync(0, false));
        }
        let bundled = crate::content::bundled_content();
        let station_content = if npc_content.join("crafting_stations.json").is_file() {
            npc_content
        } else {
            bundled.as_path()
        };
        let station_rules = crate::recipe_book::load_world_station_rules(station_content)?;
        if let Some(view) = &mut visibility {
            view.set_station_reach(&station_rules);
        }
        Ok(Arc::new(Population { visibility, twins, nodes, station_rules, actors, ambient }))
    })
}

fn ambient_over(
    npc_content: &Path,
    actors: &[(u64, u32, [f32; 3])],
    view: Option<&NpcVisibility>,
) -> io::Result<Option<Arc<NpcAmbient>>> {
    Ok(NpcAmbient::load(npc_content, actors)?.map(|mut ambient| {
        if let Some(view) = view {
            ambient.clear_idles(view.pose_row_actors());
        }
        Arc::new(ambient)
    }))
}

impl Population {
    /// The idle life for a player whose own view hides more actors. It is the shared table unless
    /// one of those actors has a part in it.
    pub(super) fn ambient_for(
        &self,
        npc_content: &Path,
        view: Option<&NpcVisibility>,
    ) -> io::Result<Option<Arc<NpcAmbient>>> {
        let (Some(shared), Some(view)) = (&self.ambient, view) else {
            return Ok(self.ambient.clone());
        };
        let hidden = |guid: &u64| view.is_excluded(*guid);
        if !self.actors.iter().any(|(guid, model, _)| hidden(guid) && shared.names(*guid, *model)) {
            return Ok(Some(Arc::clone(shared)));
        }
        let actors: Vec<_> =
            self.actors.iter().copied().filter(|(guid, ..)| !hidden(guid)).collect();
        ambient_over(npc_content, &actors, Some(view))
    }
}

/// The actors a hash-bound forging campaign marker takes away after their objective.
pub(super) fn disappearing_actors(
    marker: &Path,
    directory: &Path,
    engine: &OpeningEngine,
) -> io::Result<BTreeSet<u64>> {
    if std::fs::metadata(marker)?.len() > 4096 {
        return Err(invalid("forging campaign marker too large"));
    }
    let bytes = std::fs::read(marker)?;
    if bytes.len() > 4096 {
        return Err(invalid("forging campaign marker too large"));
    }
    let marker: serde_json::Value = serde_json::from_slice(&bytes).map_err(invalid)?;
    if marker["schema_version"] != 1
        || marker["opening_sha256"].as_str()
            != Some(engine.state().content_sha256.as_str())
    {
        return Err(invalid(
            "forging campaign marker does not match opening content",
        ));
    }
    let bindings: Vec<DisappearBinding> = serde_json::from_value(
        marker
            .get("disappear_after_interaction")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )
    .map_err(invalid)?;
    if bindings.len() > 16 {
        return Err(invalid("too many disappearing actor bindings"));
    }
    let journal = engine.journal_entries();
    let mut proof = Vec::new();
    std::fs::File::open(directory.join("opening.json"))?
        .take(524_289)
        .read_to_end(&mut proof)?;
    if proof.len() > 524_288
        || format!("{:x}", Sha256::digest(&proof)) != engine.state().content_sha256
    {
        return Err(invalid(
            "opening content changed while loading visibility bindings",
        ));
    }
    let proof: serde_json::Value = serde_json::from_slice(&proof).map_err(invalid)?;
    let mut seen = BTreeSet::new();
    for binding in bindings {
        if !seen.insert(binding.actor_guid) || !engine.actors().iter().any(|a|
            a.guid == binding.actor_guid && a.kind == "resource"
            && matches!(a.action, Some(crate::opening::OpeningTrigger::Interact {actor_guid}) if actor_guid == a.guid)) {
            return Err(invalid("invalid disappearing resource binding"));
        }
        let entry = journal
            .iter()
            .find(|e| e.quest_id == binding.stage_id)
            .ok_or_else(|| invalid("disappearing actor stage missing"))?;
        if !entry.objectives.iter().any(|g| g.id == binding.objective_id) {
            return Err(invalid("disappearing actor objective missing"));
        }
        let matched = proof["stages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["id"].as_u64() == Some(u64::from(binding.stage_id)))
            .and_then(|s| s["objectives"].as_array())
            .into_iter()
            .flatten()
            .find(|g| g["id"].as_u64() == Some(u64::from(binding.objective_id)))
            .is_some_and(|g| {
                g["trigger"]["kind"] == "interact"
                    && g["trigger"]["actor_guid"].as_u64() == Some(binding.actor_guid)
            });
        if !matched {
            return Err(invalid(
                "disappearing actor does not match interaction objective",
            ));
        }
    }
    Ok(seen)
}
