//! Content-backed zone instances, player membership, and transfer staging.
//!
//! World owns membership and field runtime under the gateway single writer.
//! Encounter calculates mutations; the gateway stages persistence and delivery.

use crate::{
    content::{ContentDb, Dungeon, NpcSpawn as ContentNpcSpawn, Rotation, Zone},
    nameplate::{self, Kind},
    npc_life::{self, Life},
    npc_notifications::{self, Notification},
    npc_presentation::{self, Cursor, Presentation},
    startup_messages::{self, ZoneDetails},
    startup_world::{self, NpcSpawn},
    zone_transition::{self, ZoneTransition},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{self, Read},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

/// Bound on scene metadata kept for the life of the process. Scene ids come only from this
/// server's own content, never from a client, so it only has to exceed what the content holds.
const MAX_RUNTIME_ZONES: usize = 4096;
/// Dungeons, houses and arenas open at once. A realm holds up to 1,024 sessions, each in at most
/// one, and an empty one stays for `empty_instance_grace_ms`.
const MAX_PRIVATE_INSTANCES: usize = 4096;
const NPC_VISIBILITY_RADIUS: f64 = 100.0; // (R) Reuses the local player-interest radius.
const NPC_VISIBILITY_LIMIT: usize = 64; // (R) Reuses the local player-interest cap.
const MAX_NPC_DATA_BYTES: u64 = 16 * 1024 * 1024;
/// (R) Regional `zone_id`s are content package labels (NPC Placement note), not
/// native zones: every regional and Legacy spawn shares the one continent
/// coordinate space, whose spawn point matches the local world zone 0.
pub(crate) const OPEN_WORLD_ZONE: u32 = 0;

/// An NPC placed with the Studio placer (`npc_placements.json`, beside the
/// Legacy spawns so their provenance stays separate).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Placement {
    pub guid: u64,
    pub model_id: u32,
    /// Client locale text id for the nameplate; 0 shows no name.
    #[serde(default)]
    pub name_string_id: u32,
    /// Label for tools; the client shows `name_string_id`.
    #[serde(default)]
    pub name: Option<String>,
    pub position: [f32; 3],
    #[serde(default)]
    pub heading: f32,
    #[serde(default = "unit_scale")]
    pub scale: f32,
    /// Other fields (`source`, notes, an EV `live_event` key) are kept when tools rewrite the
    /// file.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn unit_scale() -> f32 {
    1.0
}

/// Placed NPC GUIDs start here, clear of Legacy (1e11 + id) and battle ranges.
pub const PLACEMENT_GUID_BASE: u64 = 130_000_000_000;

#[derive(Deserialize, Serialize)]
pub struct PlacementFile {
    pub schema_version: u32,
    pub records: Vec<Placement>,
}

#[derive(Clone)]
struct VisibleNpc {
    spawn: NpcSpawn,
    name: Option<String>,
    position: [f32; 3],
    /// (R) Content yaw the actor faces; `None` when the row carries no transform.
    heading: Option<f32>,
    /// EV: the `event_calendar.json` event this row exists for; `None` rows show all year. A
    /// table loaded for play ([`NpcVisibility::load_in_season`]) hides the row while the event
    /// is not running at the view clock (`EventCalendar::is_running`).
    live_event: Option<String>,
    /// T555: minimap/overhead notifications sent right after this actor's 35/2.
    notifications: Vec<Notification>,
    /// T899: the hover cursor sent after the notifications (`npc_presentation.json`).
    cursor: Option<Cursor>,
    /// rc-0136 F4: how this actor answers a click when no content NPC row does.
    click: Option<npc_presentation::Click>,
}

impl VisibleNpc {
    /// What a viewer is sent to learn about this actor: its unframed 35/2, then its 35/10 when
    /// it has notifications (the client skips a 35/10 guid it has not spawned, `00984960`), then
    /// its 35/12 hover cursor.
    ///
    /// rc-0136 F4: an actor that carries an overhead icon is sent with its nameplate shown, or
    /// the client drops the icon with the name (L1156 hid the veins' picks this way). The
    /// actor's overhead set holds the name text (group 2), the name icon (group 1, built by
    /// `sub_9622F0` 009622f0) and the 35/10 bitmaps (`sub_BF5680` 00bf5680, group 0);
    /// `ProxiedCharacter__Process` (00973200) shows group 1 only while the hide bit is clear.
    fn draw_packets(&self) -> io::Result<Vec<Vec<u8>>> {
        let named;
        let mut spawn = &self.spawn;
        if spawn.hide_nameplate != 0 && self.notifications.iter().any(Notification::draws_overhead) {
            named = NpcSpawn {
                hide_nameplate: 0,
                ..spawn.clone()
            };
            spawn = &named;
        }
        let mut packets = vec![unframe_tunnel(&startup_world::build_add_npc(spawn))?];
        let rows: Vec<_> = self
            .notifications
            .iter()
            .map(|notification| (self.spawn.actor_id, *notification))
            .collect();
        // A row set `encode_add` refuses (too many) is dropped, never sent truncated.
        if !rows.is_empty() {
            packets.extend(npc_notifications::encode_add(&rows));
        }
        if let Some(cursor) = self.cursor {
            packets.push(npc_presentation::encode_cursors(&[(
                self.spawn.actor_id,
                cursor,
            )]));
        }
        Ok(packets)
    }

    /// F6: its idle pose, unless its AddNpc already carries another id (a boombox box), then
    /// its floor.
    fn settle(&mut self, life: &Life, zone: u32) {
        if self.spawn.animation_id == npc_life::STAND {
            if let Some(id) = life.pose(self.spawn.actor_id, self.spawn.model_id) {
                self.spawn.animation_id = id;
            }
        }
        // Free-standing scenery uses the fixed fixture transform. A body that follows
        // the floor can settle on a previous collider when the scene is refreshed.
        // Terrain-bound props already inherit a transform from the client map.
        let spawn = &mut self.spawn;
        if spawn.terrain_object_id == 0 && life.is_prop(spawn.model_id) {
            spawn.movement_type = 0;
            if spawn.has_tilt == 0 {
                let [x, _, z, _] = spawn.rotation;
                spawn.tilt = [x.atan2(z), 0.0, 0.0, 0.0];
                spawn.has_tilt = 1;
            }
            return;
        }
        self.ground(life, zone);
    }

    /// F6: a body onto its floor, keeping the AddNpc's own offset from the row. A row that is
    /// one of the zone's placed objects (`terrain_object_id`) is that object and stays.
    fn ground(&mut self, life: &Life, zone: u32) {
        if self.spawn.terrain_object_id != 0 {
            return;
        }
        let (guid, model) = (self.spawn.actor_id, self.spawn.model_id);
        if let Some(floor) = life.floor(zone, guid, model, self.position) {
            self.spawn.position[1] += floor - self.position[1];
            self.position[1] = floor;
        }
    }
}

#[derive(Clone, Copy)]
struct PickDeadline {
    session_ms: u64,
    // Only paid harvests survive logout. Transient event actors use the session clock alone.
    unix_ms: Option<u64>,
}

#[derive(Clone, Default)]
pub struct NpcVisibility {
    // (R) Parsed content is immutable during play; staged Gameplay clones share
    // it. Host content edits use copy-on-write, keeping rollback independent.
    by_zone: Arc<BTreeMap<u32, Vec<VisibleNpc>>>,
    content_keys: HashMap<u64, u64>,
    excluded: HashSet<u64>,
    quest_gates: Arc<Vec<(u64, QuestGate)>>,
    quest_hidden: BTreeSet<u64>,
    /// A moving challenge target temporarily replaces its fixed NPC for this player only.
    hidden_challenge_giver: Option<u64>,
    /// Cooldowns belong to the viewer, not the shared zone's actor records.
    picked_until: Arc<BTreeMap<u64, PickDeadline>>,
    visible: BTreeSet<u64>,
    zone_id: Option<u32>,
    // Where the last update looked from, so content reloads can resend.
    last_position: Option<[f32; 3]>,
    placed: BTreeSet<u64>,
    shared: bool,
    revision: u64,
    /// Station model -> client prompt reach; see [`Self::set_station_reach`].
    station_reach: Arc<BTreeMap<u32, f32>>,
    /// T753: world zone/region/place table from `regions.json`; `None` when the
    /// content set has no file.
    regions: Option<Arc<crate::world_regions::RegionTable>>,
    /// T775: the season table the row tags resolve against; `None` in [`Self::load`], whose
    /// rows are season-independent (T491). A table loaded for play keeps every row and hides
    /// a tagged one at view time, so a season boundary spawns/despawns it through the normal
    /// 35/2/35/3 diff.
    seasons: Option<Arc<crate::client_areas::ClientAreas>>,
    /// T775: a pinned unix-ms clock for tests and clock checks; `None` follows the wall clock.
    season_clock: Option<u64>,
    merchant: Option<u64>,
    /// F6: idle poses (`npc_poses.json`) and, from [`Self::set_floor`], the floor.
    life: Arc<Life>,
}

/// Last delivered passive actors for one shared viewer, bounded by the NPC view cap.
/// Keep only the draw inputs, not the whole copy-on-write zone or a log of edits.
#[derive(Default)]
pub struct PassiveDraws {
    sent: BTreeMap<u64, (NpcSpawn, Vec<Notification>, Option<Cursor>)>,
}

impl PassiveDraws {
    /// Forget changed bodies so `shared_view` replays their complete draw. Missing
    /// and excluded actors leave through the usual known-versus-wanted diff.
    pub fn reconcile<'a>(
        &self,
        table: &NpcVisibility,
        zone: u32,
        known: &'a BTreeSet<u64>,
    ) -> (Cow<'a, BTreeSet<u64>>, Vec<Vec<u8>>) {
        let mut kept = Cow::Borrowed(known);
        let mut removals = Vec::new();
        for (&guid, (spawn, notifications, cursor)) in &self.sent {
            let Some(row) = table.passive_row(zone, guid) else {
                continue;
            };
            if row.spawn != *spawn || row.notifications != *notifications || row.cursor != *cursor {
                kept.to_mut().remove(&guid);
                removals.push(crate::encounter::SharedFieldState::removal(guid));
            }
        }
        (kept, removals)
    }

    /// Publish only after queue acceptance. A moved viewer keeps the snapshots of
    /// actors that stayed in view; only additions and same-GUID redraws need a copy.
    pub fn commit(
        &mut self,
        table: Option<&NpcVisibility>,
        zone: u32,
        wanted: &BTreeSet<u64>,
        added: &[u64],
    ) {
        self.sent.retain(|guid, _| wanted.contains(guid));
        if let Some(table) = table {
            for &guid in added {
                if let Some(row) = table.passive_row(zone, guid) {
                    self.sent.insert(
                        guid,
                        (row.spawn.clone(), row.notifications.clone(), row.cursor),
                    );
                }
            }
        }
    }
}

/// (R) One candidate in the common passive/hostile NPC budget. Engaged actors
/// retain priority inside the radius; remaining ties use distance then GUID.
#[derive(Clone, Copy, PartialEq)]
pub struct NpcInterest {
    pub guid: u64,
    pub position: [f32; 3],
    pub engaged: bool,
}

#[derive(Deserialize)]
pub(crate) struct Rows<T> {
    pub(crate) records: Vec<T>,
}

#[derive(Deserialize)]
struct ZoneName {
    id: u32,
    name: String,
}

/// A story actor belongs to one viewer's journal, never the shared zone clock.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum QuestGate {
    /// Gone for good once the quest is completed, or already once that goal of it is met; the
    /// quests in `still_for` keep the actor until they are done.
    Until {
        until_completed: u32,
        #[serde(default)]
        until_goal: Option<u32>,
        #[serde(default)]
        still_for: Vec<u32>,
    },
    /// Comes once a quest is finished, and may go again after a later one.
    After { after_completed: u32, until_completed: Option<u32> },
    /// Drawn only between the completions of two quests.
    Between { appears_after: u32, leaves_after: u32 },
    /// The other half of `Between`: elsewhere from one completion to the next.
    Away {
        away_after: u32,
        back_after: u32,
        #[serde(default)]
        still_for: Vec<u32>,
    },
    Absent { missing_after: u32, returns_after: u32 },
    During { quest: u32, objectives: Vec<u32> },
    Outside { unless_quest: u32, objectives: Vec<u32> },
    /// Every one of them has to be open.
    All(Vec<QuestGate>),
}

impl QuestGate {
    /// Whether the person stands in the world. Whoever shares the last talk of a quest stays
    /// while its reward screen is open, until the row that comes after the quest takes over.
    fn stands(&self, journal: Option<&crate::quest_engine::QuestEngine>) -> bool {
        match self {
            Self::During { quest, objectives } | Self::Outside { unless_quest: quest, objectives }
                if journal.and_then(|q| q.closing_goal(*quest)).is_some_and(|goal| objectives.contains(&goal)) =>
            {
                matches!(self, Self::During { .. })
            }
            Self::All(gates) => gates.iter().all(|gate| gate.stands(journal)),
            _ => self.open(journal),
        }
    }

    pub(crate) fn open(&self, journal: Option<&crate::quest_engine::QuestEngine>) -> bool {
        let completed = |quest: &u32| {
            journal
                .and_then(|q| q.progress(*quest))
                .is_some_and(|p| p.status == crate::quest_engine::QuestStatus::Completed)
        };
        // Not done, and nothing before it is missing: the player has it or can still take it.
        let wanted = |quests: &[u32]| {
            journal.is_some_and(|q| quests.iter().any(|quest| q.is_ahead(*quest)))
        };
        match self {
            Self::All(gates) => gates.iter().all(|gate| gate.open(journal)),
            Self::Away { away_after, back_after, still_for } => {
                !completed(away_after) || completed(back_after) || wanted(still_for)
            }
            Self::Until { until_completed, until_goal, still_for } => {
                // Goals are met in order, so the goal is behind the player once only later ones are open.
                let passed = until_goal.is_some_and(|goal| {
                    let open = journal.map(|q| q.current_objectives(*until_completed)).unwrap_or_default();
                    !open.is_empty() && open.iter().all(|o| o.id > goal)
                });
                !completed(until_completed) && !passed || wanted(still_for)
            }
            Self::After { after_completed, until_completed } => {
                completed(after_completed) && !until_completed.as_ref().is_some_and(completed)
            }
            Self::Between { appears_after, leaves_after } => completed(appears_after) && !completed(leaves_after),
            Self::Absent { missing_after, returns_after } => {
                use crate::quest_engine::QuestStatus::{Active, Completed};
                !journal.is_some_and(|q| {
                    q.progress(*missing_after).is_some_and(|p| p.status == Completed
                        || (p.status == Active && p.counts.first() == Some(&1)))
                        && !q.progress(*returns_after).is_some_and(|p| p.status == Completed)
                })
            }
            Self::During { quest, objectives } | Self::Outside { unless_quest: quest, objectives } => {
                let present = journal.is_some_and(|q| {
                    q.current_objectives(*quest).iter().any(|goal| objectives.contains(&goal.id))
                });
                present == matches!(self, Self::During { .. })
            }
        }
    }
}

#[derive(Deserialize)]
struct RegionalNpc {
    npc_id: u64,
    quest_gate: Option<QuestGate>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    zone_id: Option<u32>,
    #[serde(default)]
    zone: Option<String>,
    #[serde(default)]
    model_id: Option<u32>,
    #[serde(default)]
    name_string_id: Option<u32>,
    #[serde(default)]
    position: Option<[f32; 3]>,
    #[serde(default)]
    position_w: Option<f32>,
    #[serde(default)]
    rotation: Option<[f32; 4]>,
    #[serde(default)]
    heading: Option<f32>,
    #[serde(default)]
    scale: Option<f32>,
    #[serde(default)]
    placement: Option<String>,
    #[serde(default)]
    placement_confidence: Option<String>,
    #[serde(default)]
    texture_alias: String,
    #[serde(default)]
    tint_alias: String,
    /// P-housing: an NPC standing inside a player's lot. The value is the lot's scene zone id
    /// (`houses.json` `zone_id`, the id the house scene transition carries), so the row is drawn
    /// only to a player inside that lot and never in the continent. `zone_id` stays the regional
    /// label the content tables group the row by.
    #[serde(default)]
    house_zone_id: Option<u32>,
    /// EV: an `event_calendar.json` event key, as an extra spawn's: an event NPC (Halloween
    /// Harry, the Snow Days snowman) is drawn only while its event runs.
    #[serde(default)]
    live_event: Option<String>,
    /// `vendor` keeps the name shown (`nameplate::Named`).
    #[serde(default)]
    roles: Vec<String>,
    /// The row's own AddNpc `hide_nameplate`, over `nameplate::hidden`'s rules.
    #[serde(default)]
    hide_nameplate: Option<bool>,
}

/// `placement_confidence` classes the loader spawns for a `video_index` row (T896, (R)): the
/// placement index's `high` and `medium`, the floor T878/T883 used to move rows. A `low` solve
/// (one sighting, one video) is stored but not drawn.
const VIDEO_DRAW_CONFIDENCE: [&str; 2] = ["high", "medium"];

impl RegionalNpc {
    /// Whether the row spawns. `legacy_data` rows carry a recovered spawn transform. A
    /// `video_index` row stands at a position solved from original-game footage, so it also
    /// needs the confidence floor. Every other positioned row spawns once it has a body: a
    /// model and a name id (AddNpc reader `0x00921a10`; a zero of either draws nothing
    /// usable). L924 (owner 2026-11-02): a known NPC stands in the world even at a
    /// reconstructed POI or zone-centre spot; the quest marker guides the player there (R).
    /// L1237 (A52): an `instance` row lives inside a dungeon by its own evidence (a boss, an
    /// enemy or a captive there), so the open world never draws it.
    fn drawn(&self) -> bool {
        let body = self.model_id.is_some_and(|model| model > 0)
            && self.name_string_id.is_some_and(|name| name > 0);
        match self.placement.as_deref() {
            Some("legacy_data") => true,
            Some("instance") => false,
            Some("video_index") => {
                self.placement_confidence
                    .as_deref()
                    .is_some_and(|confidence| VIDEO_DRAW_CONFIDENCE.contains(&confidence))
                    && body
            }
            _ => body,
        }
    }
}

#[derive(Deserialize)]
struct ExtraNpc {
    spawn_guid: u64,
    /// A static display behind a dungeon gate, not a battle starter or a talk target.
    #[serde(default)]
    dungeon_preview: bool,
    /// Optional stable NPC content key used by interaction and quest bindings.
    #[serde(default)]
    content_key: Option<u64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    model_id: u32,
    #[serde(default)]
    model_file_name: Option<String>,
    #[serde(default)]
    name_string_id: Option<u32>,
    position: [f32; 3],
    #[serde(default)]
    position_w: Option<f32>,
    #[serde(default)]
    heading: Option<f32>,
    #[serde(default)]
    capture_match: Option<serde_json::Value>,
    /// EV: an `event_calendar.json` event key; the row is drawn only while that event runs.
    #[serde(default)]
    live_event: Option<String>,
    /// T508: AddNpc display fields (reader 0x00921a10); absent keeps the content template.
    #[serde(default)]
    texture_alias: String,
    #[serde(default)]
    tint_alias: String,
    /// Locale id of the line drawn under the name; `None` keeps the template's -1 (none).
    #[serde(default)]
    sub_text_name_string_id: Option<i32>,
    #[serde(default)]
    scale: Option<f32>,
    /// Persistent AddNpc effect, including invisible scenery anchors.
    #[serde(default)]
    composite_effect_id: Option<i32>,
    /// T536 (R): the `boomboxes.json` item this prop is, a permanent dance spot. The prop is
    /// drawn like any extra row (standing as a box); `boombox::Boomboxes::permanent` makes it
    /// dance, for the whole server, from [`boombox_props`].
    #[serde(default)]
    boombox_item_id: Option<i32>,
    /// T555: the minimap and overhead notifications this actor shows (warpstones).
    #[serde(default)]
    notifications: Vec<Notification>,
    /// AddNpc `terrain_object_id`: the zone's own placed object this actor is (the four
    /// warpstone rocks that are part of the zone). With `replace_terrain_object` 0 the client
    /// adopts that object as the actor's body and builds no model (`00968c80`); an id the
    /// zone does not hold leaves the actor with no body at all.
    #[serde(default)]
    terrain_object_id: Option<i32>,
    /// The row's own AddNpc `hide_nameplate`, over `nameplate::hidden`'s rules.
    #[serde(default)]
    hide_nameplate: Option<bool>,
}

fn invalid_alias(text: &str) -> bool {
    text.len() > 120 || text.chars().any(char::is_control)
}

impl ExtraNpc {
    /// Whether the row is drawn at all: the loader and [`boombox_props`] share this one rule.
    fn drawn(&self) -> bool {
        // The client-assets catalog contains knocker_m_boss.adr but no
        // knocker_m_boss.dme base model; native NPC creation fails for it.
        // Filter at load time so authored content remains provenance intact.
        self.capture_match.is_none()
            && !self
                .model_file_name
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("knocker_m_boss.adr"))
            && self.position.iter().all(|v| v.is_finite())
            && self.content_key != Some(0)
    }

    /// T508: why the display fields refuse the load, if they do. Aliases follow the
    /// `combat.rs` text rule (at most 120 bytes, no control chars); the scale bounds are (R).
    fn display_error(&self) -> Option<&'static str> {
        if invalid_alias(&self.texture_alias) || invalid_alias(&self.tint_alias) {
            Some("invalid texture or tint alias")
        } else if self.composite_effect_id.is_some_and(|id| id <= 0) {
            Some("composite effect id is not positive")
        } else if self
            .scale
            .is_some_and(|scale| !(0.1..=10.0).contains(&scale))
        {
            Some("scale outside 0.1..=10.0")
        } else if self.sub_text_name_string_id.is_some_and(|id| id <= 0) {
            Some("sub text id is not positive")
        } else if self.notifications.len() > npc_notifications::MAX_ENTRIES {
            Some("too many notifications")
        } else {
            self.notifications.iter().find_map(Notification::validate)
        }
    }
}

/// A drawn extra row that is a permanent boombox: its actor, catalogue item and position.
#[derive(Clone, Debug, PartialEq)]
pub struct BoomboxProp {
    pub spawn_guid: u64,
    pub item_id: i32,
    pub position: [f32; 3],
    /// EV: the row's event; the box dances only while it runs (`Boomboxes::follow_events`).
    pub live_event: Option<String>,
}

/// The permanent boombox props of `npc_spawns_extra.json` (T536). A content set without the file
/// has none; one that cannot be read is an error, not an empty list.
pub fn boombox_props(content_dir: &Path) -> io::Result<Vec<BoomboxProp>> {
    let path = content_dir.join("npc_spawns_extra.json");
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let extras: Rows<ExtraNpc> = read_rows(&path)?;
    Ok(extras
        .records
        .into_iter()
        .filter(ExtraNpc::drawn)
        .filter_map(|npc| {
            Some(BoomboxProp {
                spawn_guid: npc.spawn_guid,
                item_id: npc.boombox_item_id?,
                position: npc.position,
                live_event: npc.live_event,
            })
        })
        .collect())
}

type Grounding = (Arc<BTreeMap<u32, Vec<VisibleNpc>>>, Arc<Life>);
/// What [`NpcVisibility::set_floor`] last grounded, on which terrain, and the result.
static LAST_FLOOR: Mutex<Option<(Grounding, Arc<crate::terrain::Terrain>, Grounding)>> =
    Mutex::new(None);

/// Let go of the last terrain, for a program that outlives its server.
pub fn forget_floor() {
    *LAST_FLOOR.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

impl NpcVisibility {
    pub(crate) fn merchant_visit(&mut self, id: u64) {
        self.merchant = Some(id);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// T753: the world region table `load` read from `regions.json`, if the set has one.
    pub fn region_table(&self) -> Option<&crate::world_regions::RegionTable> {
        self.regions.as_deref()
    }
    /// T753: re-read `regions.json` for `realm reload`; a refusal leaves the current
    /// table (the load publishes only after the whole file validates).
    pub fn reload_regions(&mut self, content_dir: &Path) -> io::Result<()> {
        self.regions = crate::world_regions::RegionTable::load(content_dir)?.map(Arc::new);
        Ok(())
    }
    pub fn enable_shared_interest(&mut self) {
        self.shared = true;
    }

    /// (R) Pure directed diff for the single writer. The caller owns the full
    /// known-NPC set; passive startup/movement/reload cannot bypass this budget.
    pub fn shared_view(
        &self,
        zone: u32,
        position: [f32; 3],
        shared: &[NpcInterest],
        known: &BTreeSet<u64>,
    ) -> io::Result<(BTreeSet<u64>, Vec<Vec<u8>>)> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err(invalid("NPC visibility position is not finite"));
        }
        let now_ms = self.season_now_ms();
        let passive = self.by_zone.get(&zone).into_iter().flatten().filter(|npc| {
            self.passive_shown(npc, now_ms)
        });
        let mut candidates: Vec<_> = passive
            .clone()
            .map(|npc| NpcInterest {
                guid: npc.spawn.actor_id,
                position: npc.position,
                engaged: false,
            })
            .chain(shared.iter().filter(|npc| !self.quest_hidden(npc.guid)).copied())
            .filter(|npc| npc.position.iter().all(|v| v.is_finite()))
            .map(|mut npc| {
                // (R) Retain an observed engagement; do not evict a viewer's
                // entire passive set for an unrelated fight they never saw.
                npc.engaged = npc.engaged && known.contains(&npc.guid);
                (npc, distance_squared(position, npc.position))
            })
            .filter(|(_, d)| *d <= NPC_VISIBILITY_RADIUS.powi(2))
            .collect();
        candidates.sort_by(|(a, da), (b, db)| {
            b.engaged
                .cmp(&a.engaged)
                .then(da.total_cmp(db))
                .then(a.guid.cmp(&b.guid))
        });
        let mut next = BTreeSet::new();
        for (npc, _) in candidates {
            next.insert(npc.guid);
            if next.len() == NPC_VISIBILITY_LIMIT {
                break;
            }
        }
        let mut packets = Vec::new();
        for guid in known.difference(&next) {
            packets.push(crate::encounter::SharedFieldState::removal(*guid));
        }
        for npc in passive {
            if next.contains(&npc.spawn.actor_id) && !known.contains(&npc.spawn.actor_id) {
                packets.extend(npc.draw_packets()?);
            }
        }
        Ok((next, packets))
    }

    /// (R) A viewer that is not ready or whose world is not loaded keeps its
    /// assigned instance but must forget every shared-field actor it knew. The
    /// empty wanted set makes a later ready tick re-add current actors.
    pub fn hidden_view(known: &BTreeSet<u64>) -> (BTreeSet<u64>, Vec<Vec<u8>>) {
        (
            BTreeSet::new(),
            known
                .iter()
                .map(|guid| crate::encounter::SharedFieldState::removal(*guid))
                .collect(),
        )
    }

    /// Loads regional NPC rows and the zone-less Legacy placement table.
    /// Extra spawn zones use nearest positioned regional NPC as local policy (R).
    /// Season tags are inert here: use [`Self::load_in_season`] for play.
    pub fn load(content_dir: &Path) -> io::Result<Self> {
        Self::load_with_seasons(content_dir, None, None)
    }

    /// [`Self::load`] with the season table the row tags resolve against and the clock views
    /// are judged at (`None` follows the wall clock). Every tag is validated up front, so an
    /// unknown season refuses the load naming the row before anything can be drawn.
    fn load_with_seasons(
        content_dir: &Path,
        seasons: Option<Arc<crate::client_areas::ClientAreas>>,
        season_clock: Option<u64>,
    ) -> io::Result<Self> {
        let regions = crate::world_regions::RegionTable::load(content_dir)?.map(Arc::new);
        let zones: Rows<ZoneName> = read_rows(&content_dir.join("zones.json"))?;
        let zone_ids: HashMap<_, _> = zones
            .records
            .into_iter()
            .map(|zone| (zone.name.to_lowercase(), zone.id))
            .collect();
        let mut regional = Vec::new();
        let npc_dir = content_dir.join("npcs");
        for entry in fs::read_dir(&npc_dir)? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let rows: Rows<RegionalNpc> = read_rows(&path)?;
                regional.extend(rows.records);
            }
        }
        regional.sort_by_key(|npc| npc.npc_id);

        let mut result = Self {
            regions,
            seasons,
            season_clock,
            life: Arc::new(Life::load(content_dir)?),
            ..Self::default()
        };
        let presentation = read_presentation(content_dir)?;
        let stocked = crate::npc_interaction::stocked_vendor_ids(content_dir)?;
        let vendors = regional
            .iter()
            .filter(|npc| npc.roles.iter().any(|role| role == "vendor"));
        let named = nameplate::Named::load(content_dir, vendors.map(|npc| npc.npc_id))?;
        let extras: Rows<ExtraNpc> = read_rows(&content_dir.join("npc_spawns_extra.json"))?;
        // A saved quest names the content key; a click names the drawn GUID. Neither
        // direction may depend on spawn order. Undrawn rows cannot claim a speaker.
        let mut bound = BTreeSet::new();
        for extra in &extras.records {
            let Some(key) = extra.content_key else { continue };
            if !extra.drawn() {
                continue;
            }
            if extra.dungeon_preview || extra.boombox_item_id.is_some() {
                return Err(invalid(format!("reserved NPC extra {} claims content key {key}", extra.spawn_guid)));
            }
            if !bound.insert(key) {
                return Err(invalid(format!("multiple NPC extras claim content key {key}")));
            }
            if result.content_keys.insert(extra.spawn_guid, key).is_some() {
                return Err(invalid(format!("duplicate NPC actor {}", extra.spawn_guid)));
            }
        }
        let idle_lines = crate::townsfolk_lines::load(content_dir)?;
        let bystanders: BTreeSet<u64> =
            idle_lines.values().filter_map(|person| person.spawn_guid).collect();
        let mut anchors = Vec::new();
        for npc in regional {
            let Some(position) = npc.position.filter(|p| p.iter().all(|v| v.is_finite())) else {
                continue;
            };
            let zone_id = npc
                .zone_id
                .or_else(|| {
                    npc.zone
                        .as_ref()
                        .and_then(|name| zone_ids.get(&name.to_lowercase()).copied())
                })
                // (R) Positioned legacy_data rows without a regional label are
                // part of the shared open-world coordinate space.
                .unwrap_or(OPEN_WORLD_ZONE);
            // A lot NPC lives in the lot's own scene: it anchors no continent spawn and is
            // drawn only to a player whose zone is that lot (P-housing).
            let draw_zone = npc.house_zone_id.unwrap_or(OPEN_WORLD_ZONE);
            if npc.house_zone_id.is_none() {
                anchors.push((zone_id, position));
            }
            // A gate follows the character to the extra actor that draws it.
            if let Some(gate) = &npc.quest_gate
                && let Some((&actor, _)) = result.content_keys.iter()
                    .find(|(_, key)| bound.contains(key) && **key == npc.npc_id)
            {
                Arc::make_mut(&mut result.quest_gates).push((actor, gate.clone()));
            }
            if !npc.drawn() {
                continue;
            }
            // L924: a bound extra replaces a reconstructed body, never a recovered spawn.
            if bound.contains(&npc.npc_id) {
                if npc.placement.as_deref() == Some("legacy_data") {
                    return Err(invalid(format!("NPC extra claims legacy NPC {}", npc.npc_id)));
                }
                continue;
            }
            if invalid_alias(&npc.texture_alias) || invalid_alias(&npc.tint_alias) {
                return Err(invalid(format!("NPC {}: invalid texture or tint alias", npc.npc_id)));
            }
            // Content `rotation` is a Y-axis quaternion; AddNpc wants a facing
            // direction, so prefer the heading and fall back to the quaternion yaw.
            let heading = npc
                .heading
                .or_else(|| npc.rotation.map(|q| 2.0 * q[1].atan2(q[3])));
            let rotation = facing(heading.unwrap_or(0.0));
            let mut spawn = NpcSpawn {
                actor_id: npc.npc_id,
                name_string_id: npc.name_string_id.unwrap_or(0) as i32,
                texture_alias: npc.texture_alias,
                tint_alias: npc.tint_alias,
                model_id: npc.model_id.unwrap_or(0) as i32,
                ..content_spawn_template()
            };
            // (R) Regional rows without a model or string ID retain zero-valued fields.
            spawn.position = [
                position[0],
                position[1],
                position[2],
                npc.position_w.unwrap_or(1.0),
            ];
            spawn.rotation = rotation;
            spawn.scale = npc.scale.unwrap_or(1.0);
            let name = npc.name.as_deref();
            named.mark(&mut spawn, npc.npc_id, name, npc.hide_nameplate);
            if result.content_keys.insert(npc.npc_id, npc.npc_id).is_some() {
                return Err(invalid(format!("duplicate NPC actor {}", npc.npc_id)));
            }
            if let Some(gate) = npc.quest_gate {
                Arc::make_mut(&mut result.quest_gates).push((npc.npc_id, gate));
            }
            let mut notifications = Vec::new();
            let mut cursor = presentation.apply(&mut spawn, &mut notifications);
            if stocked.contains(&npc.npc_id) {
                cursor = npc_presentation::vendor_marker(&spawn, &mut notifications, cursor);
            }
            // L1238: press-X as well as the click on any NPC the presentation table leaves out.
            cursor = cursor.or_else(|| presentation.talk_cursor_if_uncovered(spawn.name_string_id));
            result.push(
                draw_zone,
                VisibleNpc {
                    click: presentation.click(spawn.name_string_id),
                    spawn,
                    name: npc.name,
                    position,
                    heading: heading.filter(|value| value.is_finite()),
                    live_event: npc.live_event,
                    notifications,
                    cursor,
                },
            );
        }
        if anchors.is_empty() {
            return Err(invalid("NPC content has no positioned regional anchors"));
        }

        for npc in extras.records {
            if let Some(reason) = npc.display_error() {
                return Err(invalid(format!(
                    "NPC extra spawn {}: {reason}",
                    npc.spawn_guid
                )));
            }
            if !npc.drawn() {
                continue;
            }
            let mut spawn = NpcSpawn {
                actor_id: npc.spawn_guid,
                name_string_id: npc.name_string_id.unwrap_or(0) as i32,
                model_id: npc.model_id as i32,
                texture_alias: npc.texture_alias,
                composite_effect_id: npc.composite_effect_id.unwrap_or(0),
                tint_alias: npc.tint_alias,
                ..content_spawn_template()
            };
            if let Some(scale) = npc.scale {
                spawn.scale = scale;
            }
            if let Some(sub_text) = npc.sub_text_name_string_id {
                spawn.sub_text_name_string_id = sub_text;
            }
            spawn.terrain_object_id = npc.terrain_object_id.unwrap_or(0);
            spawn.position = [
                npc.position[0],
                npc.position[1],
                npc.position[2],
                npc.position_w.unwrap_or(1.0),
            ];
            spawn.rotation = facing(npc.heading.unwrap_or(0.0));
            let key = npc.content_key.unwrap_or(npc.spawn_guid);
            named.mark(&mut spawn, key, npc.name.as_deref(), npc.hide_nameplate);
            if npc.boombox_item_id.is_some() {
                crate::boombox::stand_as_box(&mut spawn);
            }
            // Turn-in replay also accepts the original GUID. A different actor cannot
            // occupy a bound key, nor can scenery reuse a speaker's GUID.
            if (npc.content_key != Some(npc.spawn_guid) && bound.contains(&npc.spawn_guid))
                || (npc.content_key.is_none() && result.content_keys.contains_key(&npc.spawn_guid))
            {
                return Err(invalid(format!("ambiguous NPC actor {}", npc.spawn_guid)));
            }
            let mut notifications = npc.notifications;
            let mut cursor = presentation.apply(&mut spawn, &mut notifications);
            if stocked.contains(&key) {
                cursor = npc_presentation::vendor_marker(&spawn, &mut notifications, cursor);
            }
            // Ambient bears have no dialogue or challenge. Quest pickups and
            // camp combatants use their own actors, not the passive scenery row.
            let effect_anchor = npc.model_id == 271 && npc.composite_effect_id.is_some()
                && npc.content_key.is_none();
            if npc.dungeon_preview || effect_anchor {
                spawn.name_string_id = 0;
                spawn.sub_text_name_string_id = -1;
                spawn.hide_nameplate = 1;
                spawn.is_interactable = 0;
                spawn.interact_range = 0;
                notifications.clear();
                cursor = None;
            } else if npc.model_id == 91 && npc.content_key.is_none() && npc.name_string_id.is_none() {
                spawn.is_interactable = 0;
                spawn.interact_range = 0;
            }
            // L1238: an extra bound to an NPC record talks like one; props and boxes do not.
            if !npc.dungeon_preview && npc.content_key.is_some() && npc.boombox_item_id.is_none() {
                cursor =
                    cursor.or_else(|| presentation.talk_cursor_if_uncovered(spawn.name_string_id));
            }
            // A bystander with lines of its own answers under its own guid, whatever its row says.
            if bystanders.contains(&npc.spawn_guid) && npc.content_key.is_none() {
                result.content_keys.insert(npc.spawn_guid, npc.spawn_guid);
                cursor = cursor.or(Some(npc_presentation::TALK));
            }
            result.push(
                OPEN_WORLD_ZONE,
                VisibleNpc {
                    click: presentation.click(spawn.name_string_id),
                    spawn,
                    name: npc.name,
                    position: npc.position,
                    heading: npc.heading.filter(|value| value.is_finite()),
                    live_event: npc.live_event,
                    notifications,
                    cursor,
                },
            );
        }
        let placements = content_dir.join("npc_placements.json");
        if placements.is_file() {
            for placement in &read_placements(&placements)? {
                result.place(placement);
            }
        }
        for npcs in Arc::make_mut(&mut result.by_zone).values_mut() {
            npcs.sort_by_key(|npc| npc.spawn.actor_id);
        }
        if let Some(areas) = &result.seasons {
            result.validate_events(areas)?;
        }
        crate::areas::Areas::load(content_dir)?.populate(&mut result);
        Ok(result)
    }

    /// These drawn actors answer a click as NPC content, each under its own guid.
    pub fn bind_content_keys(&mut self, actors: impl IntoIterator<Item = u64>) {
        for actor in actors {
            self.content_keys.insert(actor, actor);
        }
    }

    /// T491/T775: [`Self::load`] for play. Rows tagged with a `client_areas.json` season stay
    /// in the table; every view shows them only while that season is active at the wall clock,
    /// so a season boundary spawns or despawns them through the normal 35/2 / 35/3 diff without
    /// a reload. The gateway season tick forces the next shared view to re-diff when a season
    /// changes (`bin/osfr_gateway/client_area_routing.rs`).
    pub fn load_in_season(content_dir: &Path) -> io::Result<Self> {
        let areas = crate::client_areas::ClientAreas::load(content_dir)?;
        Self::load_with_seasons(content_dir, Some(Arc::new(areas)), None)
    }

    /// [`Self::load_in_season`] with a pinned clock, so tests pass a fixed instant.
    pub fn load_in_season_at(content_dir: &Path, unix_ms: u64) -> io::Result<Self> {
        let areas = crate::client_areas::ClientAreas::load(content_dir)?;
        Self::load_with_seasons(content_dir, Some(Arc::new(areas)), Some(unix_ms))
    }

    pub(crate) fn set_challenge_giver_hidden(&mut self, key: Option<u64>) {
        if self.hidden_challenge_giver != key {
            self.hidden_challenge_giver = key;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// T775: pin the clock seasonal rows are judged at (`None` follows the wall clock) and make
    /// the next view re-diff. Nothing is saved; a reconnect follows the wall clock again.
    pub fn set_season_clock(&mut self, unix_ms: Option<u64>) {
        self.season_clock = unix_ms;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Event calendar: lay the hand toggles (event key to mode, `crate::event_calendar`) over
    /// this view's seasons, and make the next view re-diff when that moved anything.
    pub fn set_event_modes(&mut self, modes: BTreeMap<String, crate::event_calendar::Mode>) {
        let moved = |areas: &mut Arc<crate::client_areas::ClientAreas>| {
            Arc::make_mut(areas).set_hand_modes(modes)
        };
        if self.seasons.as_mut().is_some_and(moved) {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// The clock a tagged row is judged at. Zero (no clock read) when the table has no season
    /// table: [`Self::load`] keeps every row, as T491's archive rule requires.
    fn season_now_ms(&self) -> u64 {
        if self.seasons.is_none() {
            return 0;
        }
        self.season_clock
            .unwrap_or_else(crate::client_areas::unix_now_ms)
    }

    /// T775/EV: whether `npc` is drawn at `now_ms`. An untagged row always is; a tagged one only
    /// while its event runs (`EventCalendar::is_running`, the one gate). An unknown event never
    /// runs (fail closed; the loader refuses such a tag before this can see it).
    fn season_shown(&self, npc: &VisibleNpc, now_ms: u64) -> bool {
        if self.quest_hidden(npc.spawn.actor_id)
            || self.hidden_challenge_giver.is_some_and(|key| self.content_keys.get(&npc.spawn.actor_id) == Some(&key))
        {
            return false;
        }
        if npc.spawn.name_string_id == 440_941 && self.merchant.is_some_and(|id| id != npc.spawn.actor_id) {
            return false;
        }
        let Some(key) = npc.live_event.as_deref() else {
            return true;
        };
        (self.seasons.as_ref()).is_none_or(|areas| areas.calendar().is_running(key, areas, now_ms))
    }

    fn passive_shown(&self, npc: &VisibleNpc, now_ms: u64) -> bool {
        let guid = npc.spawn.actor_id;
        !self.excluded.contains(&guid)
            && !self.plant_spent(guid)
            && self.season_shown(npc, now_ms)
    }

    /// Every `live_event` tag must name an `event_calendar.json` event; a typo refuses the whole
    /// table naming the spawn, as [`Self::retain_in_season`] does. A content set with no calendar
    /// has no events to name: its tagged rows never run (fail closed) and the load stands.
    fn validate_events(&self, areas: &crate::client_areas::ClientAreas) -> io::Result<()> {
        if areas.calendar().is_empty() {
            return Ok(());
        }
        let unknown = |npc: &&VisibleNpc| {
            (npc.live_event.as_deref()).is_some_and(|key| !areas.calendar().has_event(key))
        };
        match self.by_zone.values().flatten().find(unknown) {
            Some(npc) => Err(unknown_event(npc)),
            None => Ok(()),
        }
    }

    /// Drops the rows of events `active` reports as over; `None` means the event is not
    /// defined, which fails the call (naming the row) and drops nothing. This is the load-time
    /// physical rule before T775's view gate; the live path keeps the rows and
    /// [`Self::season_shown`] hides them, so they return when the event does.
    pub fn retain_in_season(&mut self, active: impl Fn(&str) -> Option<bool>) -> io::Result<()> {
        let mut over = BTreeSet::new();
        for npc in self.by_zone.values().flatten() {
            let Some(key) = npc.live_event.as_deref() else {
                continue;
            };
            match active(key) {
                None => return Err(unknown_event(npc)),
                Some(false) => {
                    over.insert(npc.spawn.actor_id);
                }
                Some(true) => {}
            }
        }
        if over.is_empty() {
            return Ok(());
        }
        for npcs in Arc::make_mut(&mut self.by_zone).values_mut() {
            npcs.retain(|npc| !over.contains(&npc.spawn.actor_id));
        }
        self.content_keys.retain(|guid, _| !over.contains(guid));
        Ok(())
    }

    /// Add or replace a placed NPC in the open world. Call [`Self::remove`]
    /// first when it may already be visible, so the client drops the old one.
    pub fn place(&mut self, placement: &Placement) {
        // Like a non-finite position, an id the AddNpc i32 cannot carry is not drawn.
        let (Ok(name_string_id), Ok(model_id)) = (
            i32::try_from(placement.name_string_id),
            i32::try_from(placement.model_id),
        ) else {
            return;
        };
        if !placement.position.iter().all(|v| v.is_finite()) {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        let mut spawn = NpcSpawn {
            actor_id: placement.guid,
            name_string_id,
            model_id,
            ..content_spawn_template()
        };
        let p = placement.position;
        spawn.position = [p[0], p[1], p[2], 1.0];
        spawn.rotation = facing(placement.heading);
        spawn.scale = placement.scale;
        // AddNpc's literal name; whether the nameplate shows it without a
        // locale id is the World Builder native text check.
        spawn.npc_name = placement.name.clone().unwrap_or_default();
        let hide = nameplate::hidden(model_id, &spawn.npc_name, Kind::Npc, None);
        spawn.hide_nameplate = u8::from(hide);
        apply_reach(&self.station_reach, &mut spawn);
        self.replace(OPEN_WORLD_ZONE, VisibleNpc {
            spawn,
            name: placement.name.clone(),
            position: p,
            heading: Some(placement.heading).filter(|value| value.is_finite()),
            live_event: (placement.extra.get("live_event"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            notifications: Vec::new(),
            cursor: None,
            click: None,
        });
        self.placed.insert(placement.guid);
    }

    /// Swap every placed NPC for `placements` (a reload of
    /// `npc_placements.json`), returning the 35/3 removals and 35/2 additions.
    pub fn replace_placements(&mut self, placements: &[Placement]) -> io::Result<Vec<Vec<u8>>> {
        for guid in std::mem::take(&mut self.placed) {
            self.remove(guid);
        }
        // Drop the old copies from the client before sending the new ones.
        let mut packets = self.refresh()?;
        for placement in placements {
            self.place(placement);
        }
        packets.extend(self.refresh()?);
        Ok(packets)
    }

    /// Re-run the last visibility update (after content changed).
    pub fn refresh(&mut self) -> io::Result<Vec<Vec<u8>>> {
        match (self.zone_id, self.last_position) {
            (Some(zone), Some(position)) => self.update_scene(zone, position, zone != OPEN_WORLD_ZONE),
            _ => Ok(Vec::new()),
        }
    }

    /// Remove an actor; the next [`Self::update`] sends its 35/3 removal.
    pub fn remove(&mut self, actor_id: u64) -> bool {
        self.revision = self.revision.wrapping_add(1);
        self.placed.remove(&actor_id);
        for rows in Arc::make_mut(&mut self.by_zone).values_mut() {
            if let Ok(index) = rows.binary_search_by_key(&actor_id, |npc| npc.spawn.actor_id) {
                rows.remove(index);
                return true;
            }
        }
        false
    }

    /// Add a static content actor (e.g. a battle spawner) to the open world.
    /// It is sent by proximity like every other NPC: the client ignores actors
    /// spawned far away at login (spawner unseen in native runs 015208/015919).
    pub fn add_static_actor(
        &mut self,
        actor_id: u64,
        name: &str,
        name_string_id: i32,
        model_id: i32,
        position: [f32; 3],
        nameplate_image_id: i32,
    ) {
        self.revision = self.revision.wrapping_add(1);
        let mut spawn = NpcSpawn {
            actor_id,
            name_string_id,
            model_id,
            nameplate_image_id,
            ..content_spawn_template()
        };
        if nameplate_image_id > 0 {
            // The overhead icon falls back to NameplateImageId only when the
            // ActiveProfile does not select a configured icon first
            // (009622f0); a plain actor uses profile 0.
            spawn.active_profile = 0;
        }
        spawn.position = [position[0], position[1], position[2], 1.0];
        spawn.rotation = facing(0.0);
        self.add_prepared_actor(OPEN_WORLD_ZONE, spawn, name.to_string(), position);
    }

    /// T524: insert a static content actor whose AddNpc presentation fields are already set
    /// (composite effect, interact range, rare subtitle), such as a sparkling collection node
    /// or its invisible effect companion. Shown by proximity like every static actor.
    pub(crate) fn add_prepared_actor(&mut self, zone: u32, spawn: NpcSpawn, name: String, position: [f32; 3]) {
        self.revision = self.revision.wrapping_add(1);
        self.replace(zone, VisibleNpc {
            spawn,
            name: Some(name),
            position,
            // (R) Static actors keep the approach rule; no content yaw is sent.
            heading: None,
            // EV: a node or a spawner its owner adds and removes itself, event gate included.
            live_event: None,
            notifications: Vec::new(),
            cursor: None,
            click: None,
        });
    }

    /// An area's own actor (`crate::areas`): scenery, a door or something to pick.
    pub(crate) fn add_area_actor(
        &mut self,
        zone: u32,
        spawn: NpcSpawn,
        name: String,
        click: Option<npc_presentation::Click>,
        door: bool,
    ) {
        let [x, y, z, _] = spawn.position;
        let [sin, _, cos, _] = spawn.rotation;
        self.replace(zone, VisibleNpc {
            name: Some(name),
            position: [x, y, z],
            heading: Some(sin.atan2(cos)),
            live_event: None,
            notifications: Vec::new(),
            cursor: (door || click.is_some()).then_some(npc_presentation::TALK),
            click,
            spawn,
        });
    }

    /// F6: the one way a row enters the table. It takes its idle pose and, once the session's
    /// terrain is known, its floor ([`crate::npc_life`]); load sorts the rows once at the end.
    fn push(&mut self, zone: u32, mut npc: VisibleNpc) {
        npc.settle(&self.life, zone);
        Arc::make_mut(&mut self.by_zone)
            .entry(zone)
            .or_default()
            .push(npc);
    }

    fn replace(&mut self, zone: u32, mut npc: VisibleNpc) {
        npc.settle(&self.life, zone);
        let rows = Arc::make_mut(&mut self.by_zone).entry(zone).or_default();
        match rows.binary_search_by_key(&npc.spawn.actor_id, |old| old.spawn.actor_id) {
            Ok(i) => rows[i] = npc,
            Err(i) => rows.insert(i, npc),
        }
    }

    fn actor_mut(&mut self, actor_id: u64) -> Option<&mut VisibleNpc> {
        Arc::make_mut(&mut self.by_zone).values_mut().find_map(|rows| {
            let i = rows.binary_search_by_key(&actor_id, |npc| npc.spawn.actor_id).ok()?;
            Some(&mut rows[i])
        })
    }

    /// F6: ground every row on the session's terrain, and every row added later. The first
    /// terrain stays: rows are grounded once from their authored height.
    pub fn set_floor(&mut self, terrain: Option<Arc<crate::terrain::Terrain>>) {
        let Some(terrain) = terrain.filter(|_| !self.life.has_floor()) else {
            return;
        };
        self.revision = self.revision.wrapping_add(1);
        // Every login grounds the same shared rows on the same terrain: keep the last answer.
        let authored = (Arc::clone(&self.by_zone), Arc::clone(&self.life));
        if let Some((rows, floor, grounded)) =
            &*LAST_FLOOR.lock().unwrap_or_else(PoisonError::into_inner)
            && Arc::ptr_eq(&rows.0, &authored.0)
            && Arc::ptr_eq(&rows.1, &authored.1)
            && Arc::ptr_eq(floor, &terrain)
        {
            (self.by_zone, self.life) = grounded.clone();
            return;
        }
        Arc::make_mut(&mut self.life).set_floor(Arc::clone(&terrain));
        let life = Arc::clone(&self.life);
        for (zone, npcs) in Arc::make_mut(&mut self.by_zone).iter_mut() {
            for npc in npcs {
                npc.ground(&life, *zone);
            }
        }
        let grounded = (Arc::clone(&self.by_zone), life);
        *LAST_FLOOR.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((authored, terrain, grounded));
    }

    /// Catalogue-only tools see all placements. A bound viewer sees the matching stage,
    /// including a starter retained for a retry after taking the optional prize exit.
    pub(crate) fn sync_quest_actors(
        &mut self,
        journal: Option<&crate::quest_engine::QuestEngine>,
        encounters: Option<&crate::encounter::EncounterEngine>,
    ) -> bool {
        // On an existing regional NPC (Docaloc), the gate controls the battle action,
        // not the NPC. Its ordinary quests must remain reachable before and afterwards.
        let starters = encounters.into_iter().filter_map(|e| e.entrances())
            .flat_map(|t| &t.entrances)
            .filter(|row| !self.content_keys.contains_key(&row.guid))
            .filter_map(|row| Some((row.guid, row.quest_gate.as_ref()?)))
            .filter_map(|(guid, gate)| (!gate.open(journal)).then_some(guid));
        let regional = self.quest_gates.iter()
            .filter_map(|(guid, gate)| (!gate.stands(journal)).then_some(*guid));
        let mut hidden: BTreeSet<_> = regional.chain(starters).collect();
        if let Some(engine) = encounters {
            for &(npc, guid, battle) in engine.quest_starters() {
                hidden.insert(npc);
                if journal.and_then(|quests| engine.quest_route(npc, quests)) != Some(battle) {
                    hidden.insert(guid);
                }
            }
        }
        if self.quest_hidden == hidden {
            return false;
        }
        self.quest_hidden = hidden;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub(crate) fn quest_hidden(&self, guid: u64) -> bool {
        self.quest_hidden.contains(&guid)
    }

    /// Add every battle spawner as a static actor, with its combat marker (T879).
    pub fn add_battle_spawners(&mut self, engine: &crate::encounter::EncounterEngine) {
        // No shared quest starter stands until the viewer's journal selects its route.
        for &(npc, guid, _) in engine.quest_starters() {
            self.quest_hidden.insert(npc);
            self.quest_hidden.insert(guid);
        }
        for (guid, name, name_id, model_id, position, icon) in
            engine.battle_spawners().into_iter().chain(engine.entrance_spawners())
        {
            if engine.entrance(guid).is_none() || !self.content_keys.contains_key(&guid) {
                self.add_static_actor(guid, &name, name_id, model_id, position, icon);
            }
        }
        for (guid, marker) in engine.battle_markers() {
            if engine.entrance(guid).is_none() || !self.content_keys.contains_key(&guid) {
                self.set_notifications(guid, vec![marker]);
            }
        }
        // A door faces the way its point of interest does, at its own scale.
        for npc in (Arc::make_mut(&mut self.by_zone).values_mut()).flatten() {
            if let Some((heading, scale)) = engine.entrance_pose(npc.spawn.actor_id)
                && !self.content_keys.contains_key(&npc.spawn.actor_id)
            {
                (npc.spawn.rotation, npc.spawn.scale) = (facing(heading), scale);
                if let Some((battle, _)) = engine.entrance(npc.spawn.actor_id) {
                    npc.live_event = engine.battle_event(battle).map(|(_, key)| key.to_owned());
                }
            }
        }
    }

    /// T555: give a drawn static actor (a harvest node) its notifications; the next view sends
    /// them after its 35/2. Content validated them at load ([`Notification::validate`]).
    pub(crate) fn set_notifications(&mut self, actor_id: u64, notifications: Vec<Notification>) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(npc) = self.actor_mut(actor_id) {
            npc.notifications = notifications;
        }
    }

    /// An actor's 35/12 hover cursor, sent with its next draw.
    pub(crate) fn set_cursor(&mut self, actor_id: u64, cursor: Option<Cursor>) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(npc) = self.actor_mut(actor_id) {
            npc.cursor = cursor;
        }
    }


    /// (R) Station models (`crafting_stations.json`) carry the station radius as
    /// their client prompt reach: AddNpc float `unknown_float_51` (reader
    /// `00921a10`), which dispatch `0092f997` stores at actor+0x1818 through
    /// `008b3320`, falling back to the session's 7 m when it is not positive. The
    /// X prompt (`00baf6e0`) then matches the server's station reach, as the
    /// opening actors already do. Later placements of these models get it too.
    pub fn set_station_reach(&mut self, rules: &[crate::recipe_book::WorldStationRule]) {
        self.station_reach = Arc::new(
            rules
                .iter()
                .map(|rule| (rule.model_id, rule.interact_range))
                .collect(),
        );
        for npc in Arc::make_mut(&mut self.by_zone).values_mut().flatten() {
            apply_reach(&self.station_reach, &mut npc.spawn);
        }
    }

    // The shared view decides season and range. Excluded field actors get their
    // initialization from the shared simulation, not the passive table.
    fn passive_row(&self, zone: u32, guid: u64) -> Option<&VisibleNpc> {
        if self.excluded.contains(&guid) {
            return None;
        }
        let rows = self.by_zone.get(&zone)?;
        let index = rows
            .binary_search_by_key(&guid, |row| row.spawn.actor_id)
            .ok()?;
        Some(&rows[index])
    }

    /// Model of a visible content actor, for content-defined fixtures such as
    /// crafting stations and the T507 ambient pass. Excluded actors, and a
    /// season-gated actor whose season is over, have none.
    /// Every `by_zone` row list is sorted by actor id (load and `place`), so a
    /// lookup is one binary search per zone until the actor's zone is reached.
    pub fn model_of(&self, actor_id: u64) -> Option<u32> {
        self.model_location(actor_id).map(|(model, _, _)| model)
    }

    /// Model, zone and position of the same season-visible interaction target.
    pub(crate) fn model_location(&self, actor_id: u64) -> Option<(u32, u32, [f32; 3])> {
        if self.excluded.contains(&actor_id) || self.plant_spent(actor_id) {
            return None;
        }
        let now_ms = self.season_now_ms();
        self.by_zone.iter().find_map(|(&zone, npcs)| {
            let index = npcs
                .binary_search_by_key(&actor_id, |npc| npc.spawn.actor_id)
                .ok()?;
            let npc = &npcs[index];
            self.season_shown(npc, now_ms).then_some(())?;
            Some((u32::try_from(npc.spawn.model_id).ok()?, zone, npc.position))
        })
    }

    /// (T552) Every non-excluded content actor's runtime GUID, client model and position,
    /// for the conversation, idle and look-at schedules fixed at gameplay load. Season is
    /// deliberately not applied here: the schedules are keyed by GUID and each firing is
    /// gated by [`Self::model_of`], so an actor whose season starts later plays from then on
    /// (and an out-of-season conversation member only leaves its turns silent).
    pub fn ambient_actors(&self) -> impl Iterator<Item = (u64, u32, [f32; 3])> + '_ {
        self.by_zone
            .values()
            .flatten()
            .filter(|npc| !self.excluded.contains(&npc.spawn.actor_id))
            .filter_map(|npc| {
                let model_id = u32::try_from(npc.spawn.model_id).ok()?;
                Some((npc.spawn.actor_id, model_id, npc.position))
            })
    }

    /// Actors with their own pose row (`npc_poses.json` `animation_id`): a child with no seat
    /// stands, so the model's ambient idle table must not push its sit loop over the row. Their
    /// emotes, conversation turns and look-at stay.
    pub fn pose_row_actors(&self) -> impl Iterator<Item = u64> + '_ {
        self.by_zone
            .values()
            .flatten()
            .map(|npc| npc.spawn.actor_id)
            .filter(|guid| self.life.has_pose_row(*guid))
    }

    /// F6: every row this table draws, by draw zone, as its AddNpc carries it (excluded rows,
    /// such as field enemies drawn by the encounter, are not this table's).
    pub fn drawn_spawns(&self) -> impl Iterator<Item = (u32, &NpcSpawn)> + '_ {
        self.by_zone
            .iter()
            .flat_map(|(zone, npcs)| npcs.iter().map(move |npc| (*zone, &npc.spawn)))
            .filter(|(_, spawn)| !self.excluded.contains(&spawn.actor_id))
    }

    /// F6: the pose table and floor every row was settled with.
    pub fn life(&self) -> &Life {
        &self.life
    }

    /// Model and position of a loaded actor, including one hidden from this
    /// viewer (a collected or replaced coin, or a field actor): the authoring
    /// commands need the content row, not this viewer's filtered view (T525).
    /// A season-gated row whose season is over is not loaded for play.
    pub fn authored_spawn(&self, actor_id: u64) -> Option<(u32, [f32; 3])> {
        let npc = self.find_actor(actor_id)?;
        Some((u32::try_from(npc.spawn.model_id).ok()?, npc.position))
    }

    fn find_actor(&self, actor_id: u64) -> Option<&VisibleNpc> {
        let now_ms = self.season_now_ms();
        self.by_zone
            .values()
            .flatten()
            .find(|npc| npc.spawn.actor_id == actor_id && self.season_shown(npc, now_ms))
    }

    /// Validate an open-world prop independently of today's season. A bound body
    /// can also serve as a prop only for a compatible regional interaction.
    pub(crate) fn has_world_prop(&self, guid: u64, accepts_key: impl FnOnce(u64) -> bool) -> bool {
        self.passive_row(OPEN_WORLD_ZONE, guid).is_some()
            && self.content_keys.get(&guid).is_none_or(|&key| accepts_key(key))
    }

    /// Where a content actor stands, for click reach checks. Excluded and removed actors have
    /// no position.
    pub fn actor_position(&self, actor_id: u64) -> Option<[f32; 3]> {
        self.shown(actor_id).map(|npc| npc.position)
    }

    /// rc-0136 F4: a drawn actor's dressing click (`npc_presentation.json` `click`), where it
    /// stands, its name, and until when (session ms) this player's harvest of it is spent.
    pub fn dressing(
        &self,
        actor_id: u64,
    ) -> Option<(npc_presentation::Click, [f32; 3], Option<String>, u64)> {
        self.dressing_in(OPEN_WORLD_ZONE, actor_id)
    }

    pub(crate) fn dressing_in(
        &self,
        zone: u32,
        actor_id: u64,
    ) -> Option<(npc_presentation::Click, [f32; 3], Option<String>, u64)> {
        // A stale click still needs its cooldown answer, not another reward.
        let npc = self.passive_row(zone, actor_id)?;
        if !self.season_shown(npc, self.season_now_ms()) {
            return None;
        }
        let until = self.picked_until.get(&actor_id).map_or(0, |end| end.session_ms);
        Some((npc.click?, npc.position, npc.name.clone(), until))
    }

    /// Temporarily hide a dressing actor for this session only.
    pub fn pick(&mut self, actor_id: u64, until_ms: u64) {
        self.mark_picked(actor_id, until_ms, None);
    }

    fn mark_picked(&mut self, actor_id: u64, session_ms: u64, unix_ms: Option<u64>) {
        Arc::make_mut(&mut self.picked_until).insert(actor_id, PickDeadline { session_ms, unix_ms });
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn harvest_plant(&mut self, guid: u64, now_ms: u64, seconds: u32) {
        let delay = u64::from(seconds) * 1_000;
        let expiry = self.season_now_ms().saturating_add(delay);
        self.mark_picked(guid, now_ms.saturating_add(delay), Some(expiry));
    }

    pub(crate) fn plant_regrowth(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.picked_until.iter().filter_map(|(&guid, end)| end.unix_ms.map(|ms| (guid, ms)))
    }

    /// Rebase once at login. The saved clock may be ahead, or the actor may have
    /// changed since logout; never hide anything beyond its current harvest window.
    pub(crate) fn resume_plants(&mut self, saved: BTreeMap<u64, u64>, now_ms: u64) {
        let unix_ms = self.season_now_ms();
        for (guid, expiry) in saved {
            let Some(click) = self.passive_row(OPEN_WORLD_ZONE, guid).and_then(|row| row.click) else {
                continue;
            };
            if click.item_id.is_none() || self.content_keys.contains_key(&guid) {
                continue;
            }
            let remaining = expiry.saturating_sub(unix_ms).min(u64::from(click.regrow_seconds) * 1_000);
            if remaining > 0 {
                self.mark_picked(guid, now_ms.saturating_add(remaining), Some(unix_ms + remaining));
            }
        }
    }

    pub(crate) fn plant_spent(&self, guid: u64) -> bool {
        self.picked_until.contains_key(&guid)
    }

    pub(crate) fn regrow_plants(&mut self, now_ms: u64) -> bool {
        if !self.picked_until.values().any(|end| end.session_ms <= now_ms) {
            return false;
        }
        Arc::make_mut(&mut self.picked_until).retain(|_, end| end.session_ms > now_ms);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// F3: the nameplate text id and position of a shown actor (a Station Cash display is known
    /// by the name of the item it shows).
    pub fn actor_name_at(&self, actor_id: u64) -> Option<(i32, [f32; 3])> {
        self.shown(actor_id).map(|npc| (npc.spawn.name_string_id, npc.position))
    }

    fn shown(&self, actor_id: u64) -> Option<&VisibleNpc> {
        if self.excluded.contains(&actor_id) || self.plant_spent(actor_id) {
            return None;
        }
        self.find_actor(actor_id)
    }

    /// The drawn world NPC standing at exactly this spot with this model.
    pub fn actor_at(&self, model_id: i32, position: [f32; 3]) -> Option<u64> {
        self.by_zone
            .values()
            .flatten()
            .find(|npc| {
                npc.spawn.model_id == model_id
                    && distance_squared(npc.position, position) < 0.01
                    && !self.excluded.contains(&npc.spawn.actor_id)
            })
            .map(|npc| npc.spawn.actor_id)
    }

    /// Whether the table draws an actor of this model within `reach` metres (level distance) of
    /// `position`: the same thing as a login-stream row there, which must then stay unsent or
    /// the viewer gets it twice. Excluded rows and seasons are ignored: a row the table owns is
    /// the table's to show or hide.
    pub fn draws_model_near(&self, model_id: i32, position: [f32; 3], reach: f32) -> bool {
        self.by_zone.values().flatten().any(|npc| {
            npc.spawn.model_id == model_id
                && (npc.position[0] - position[0]).hypot(npc.position[2] - position[2]) <= reach
                && (npc.position[1] - position[1]).abs() <= reach
        })
    }

    pub fn exclude_actor_guids(&mut self, actor_guids: impl IntoIterator<Item = u64>) {
        self.hide_actor_guids(actor_guids);
        self.visible.retain(|guid| !self.excluded.contains(guid));
    }

    /// Hide actors from this viewer but keep the shown ones in `visible`, so the next
    /// [`Self::update`] sends their 35/3 (a coin the client already drew).
    /// `exclude_actor_guids` forgets them silently, which only suits actors the client
    /// never received or removes itself.
    pub(crate) fn is_excluded(&self, actor_id: u64) -> bool {
        self.excluded.contains(&actor_id)
    }

    pub fn hide_actor_guids(&mut self, actor_guids: impl IntoIterator<Item = u64>) {
        self.revision = self.revision.wrapping_add(1);
        self.excluded.extend(actor_guids);
    }

    /// A shown actor's content key. An excluded actor, or one whose season is over, has none:
    /// a client cannot interact with an actor the server is not drawing.
    pub fn content_key(&self, runtime_guid: u64) -> Option<u64> {
        self.interaction_actor(runtime_guid).map(|(key, _)| key)
    }

    /// Bind the menu and its reach to the same shown body, including any placement
    /// offset or terrain correction relative to the regional catalogue.
    pub(crate) fn interaction_actor(&self, runtime_guid: u64) -> Option<(u64, [f32; 3])> {
        let key = *self.content_keys.get(&runtime_guid)?;
        let (_, _, at) = self.model_location(runtime_guid)?;
        Some((key, at))
    }

    /// The actors this tracker has sent and not removed (empty in shared mode).
    pub fn visible(&self) -> &BTreeSet<u64> {
        &self.visible
    }

    /// `(runtime guid, content key, name string id)` for each of `guids` that is a shown
    /// content actor: what a quest marker needs. One pass over the table for any number of guids.
    pub fn marker_targets<'a>(
        &'a self,
        guids: &'a BTreeSet<u64>,
    ) -> impl Iterator<Item = (u64, u64, i32)> + 'a {
        self.marker_candidates(guids).filter_map(|(guid, key, name)| Some((guid, key?, name)))
    }

    /// Seasonal assignments can mark an ambient body without giving it a permanent menu.
    pub(crate) fn marker_candidates<'a>(
        &'a self,
        guids: &'a BTreeSet<u64>,
    ) -> impl Iterator<Item = (u64, Option<u64>, i32)> + 'a {
        let now_ms = self.season_now_ms();
        let shown = self.by_zone.values().flatten();
        shown
            .filter(move |npc| {
                guids.contains(&npc.spawn.actor_id)
                    && !self.excluded.contains(&npc.spawn.actor_id)
                    && self.season_shown(npc, now_ms)
            })
            .map(move |npc| {
                let guid = npc.spawn.actor_id;
                (guid, self.content_keys.get(&guid).copied(), npc.spawn.name_string_id)
            })
    }

    /// Placed actor model ids and positions, for content-defined scene fixtures
    /// such as crafting stations. Zones use the open-world label recorded by
    /// the loader. A season-gated row is absent while its season is over.
    pub fn model_actors(&self) -> impl Iterator<Item = (u32, u32, [f32; 3])> + '_ {
        let now_ms = self.season_now_ms();
        self.by_zone.iter().flat_map(move |(&zone_id, actors)| {
            actors
                .iter()
                .filter(move |actor| self.season_shown(actor, now_ms))
                .map(move |actor| {
                    (
                        zone_id,
                        u32::try_from(actor.spawn.model_id).unwrap_or(0),
                        actor.position,
                    )
                })
        })
    }

    /// Content NPC targets for the developer teleport index. The same rows
    /// back 35/2 visibility: regional rows [`RegionalNpc::drawn`] accepts and renderable
    /// extra spawns only. Runtime-excluded startup actors and out-of-season rows
    /// stay out.
    pub fn teleport_targets(&self, zone_id: u32) -> Vec<crate::dev_teleport::Target> {
        let now_ms = self.season_now_ms();
        self.by_zone
            .get(&zone_id)
            .into_iter()
            .flatten()
            .filter(|npc| {
                self.passive_shown(npc, now_ms)
            })
            .map(|npc| {
                crate::dev_teleport::Target::content_npc(
                    npc.spawn.actor_id,
                    npc.name.as_deref(),
                    zone_id,
                    npc.position,
                    npc.heading,
                )
            })
            .collect()
    }

    /// Returns unframed 35/2 additions and 35/3 removals for the current view.
    pub fn update(&mut self, zone_id: u32, position: [f32; 3]) -> io::Result<Vec<Vec<u8>>> {
        self.update_scene(zone_id, position, false)
    }

    pub(crate) fn update_scene(
        &mut self,
        zone_id: u32,
        position: [f32; 3],
        private_scene: bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        if !position.iter().all(|value| value.is_finite()) {
            return Err(invalid("NPC visibility position is not finite"));
        }
        if self.shared && (!private_scene || zone_id == OPEN_WORLD_ZONE) {
            // Re-entering the same property needs fresh actors on the new scene.
            if self.zone_id.take().is_some() {
                self.visible.clear();
                self.last_position = None;
            }
            return Ok(Vec::new());
        }
        if self.zone_id != Some(zone_id) {
            self.visible.clear();
            self.zone_id = Some(zone_id);
        }
        self.last_position = Some(position);
        let now_ms = self.season_now_ms();
        let mut candidates: Vec<_> = self
            .by_zone
            .get(&zone_id)
            .into_iter()
            .flatten()
            .filter(|npc| {
                self.passive_shown(npc, now_ms)
            })
            .map(|npc| (distance_squared(position, npc.position), npc))
            .filter(|(distance, _)| *distance <= NPC_VISIBILITY_RADIUS * NPC_VISIBILITY_RADIUS)
            .collect();
        candidates.sort_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| left.1.spawn.actor_id.cmp(&right.1.spawn.actor_id))
        });
        let next: BTreeSet<_> = candidates
            .iter()
            .take(NPC_VISIBILITY_LIMIT)
            .map(|(_, npc)| npc.spawn.actor_id)
            .collect();
        let mut packets = Vec::new();
        for guid in self.visible.difference(&next) {
            let mut bytes = vec![35, 0, 3, 0];
            bytes.extend(1_u16.to_le_bytes());
            bytes.extend(guid.to_le_bytes());
            bytes.extend([0; 17]);
            packets.push(bytes);
        }
        for (_, npc) in candidates.into_iter().take(NPC_VISIBILITY_LIMIT) {
            if !self.visible.contains(&npc.spawn.actor_id) {
                packets.extend(npc.draw_packets()?);
            }
        }
        self.visible = next;
        Ok(packets)
    }
}

/// Base AddNpc fields for content spawns: the values shared by all 23 captured
/// startup AddNpc rows (`startup.json` `world.npc_spawns`, reader `00921a10`).
/// The derived all-zero default left content NPCs non-interactable natively
/// (run 034759: `is_interactable` 0, `interact_range` 0). Captured-constant
/// fields whose meaning is unresolved are copied as-is.
/// The common AddNpc of a content actor, for a host that places one by its number.
pub fn content_actor() -> NpcSpawn {
    content_spawn_template()
}

pub(crate) fn content_spawn_template() -> NpcSpawn {
    NpcSpawn {
        chat_bubble_foreground_color: 408_679,
        chat_bubble_background_color: 13_951_728,
        chat_bubble_size: 1,
        scale: 1.0,
        animation_id: npc_life::STAND,
        disposition: 1,
        unknown_flag_16: 1,
        interact_range: 100,
        walk_animation_id: -1,
        run_animation_id: -1,
        stand_animation_id: -1,
        sub_text_name_string_id: -1,
        area_definition_id: -1,
        is_interactable: 1,
        movement_type: 2,
        active_profile: 8,
        unknown_field_68: 3442,
        ..NpcSpawn::default()
    }
}

/// AddNpc `rotation` is a facing direction `(sin h, 0, cos h, 0)`, not a
/// quaternion: every captured startup AddNpc has this shape (y = w = 0), and
/// the native run 034234 showed spawns tipped over with a Z-axis quaternion.
/// The heading convention matches Legacy's spawn data (R until a capture
/// pairs a heading with a non-staged rotation).
pub(crate) fn facing(heading: f32) -> [f32; 4] {
    [heading.sin(), 0.0, heading.cos(), 0.0]
}

fn apply_reach(reach: &BTreeMap<u32, f32>, spawn: &mut NpcSpawn) {
    if let Some(range) = u32::try_from(spawn.model_id)
        .ok()
        .and_then(|model| reach.get(&model))
    {
        spawn.unknown_float_51 = *range;
    }
}

fn distance_squared(left: [f32; 3], right: [f32; 3]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(a, b)| f64::from(*a - b).powi(2))
        .sum()
}

/// T899: `npc_presentation.json`, or an empty table when the content set has none.
fn read_presentation(content_dir: &Path) -> io::Result<Presentation> {
    let path = content_dir.join(npc_presentation::CONTENT_FILE);
    let rows = if path.is_file() {
        read_rows(&path)?.records
    } else {
        Vec::new()
    };
    Presentation::new(rows).map_err(|reason| invalid(format!("NPC presentation: {reason}")))
}

pub(crate) fn read_rows<T: DeserializeOwned>(path: &Path) -> io::Result<Rows<T>> {
    if !fs::metadata(path)?.is_file() {
        return Err(invalid("NPC content file is not a regular file"));
    }
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > MAX_NPC_DATA_BYTES {
        return Err(invalid("NPC content file exceeds 16 MiB"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_NPC_DATA_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_NPC_DATA_BYTES {
        return Err(invalid("NPC content file exceeds 16 MiB"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("invalid NPC content JSON: {error}")))
}

/// Read the live placement table with the startup loader's bounds (regular
/// file, 16 MiB) and row schema. A malformed, oversized or non-regular file is
/// an error, not an empty table: the caller keeps the rows it already has.
pub fn read_placements(path: &Path) -> io::Result<Vec<Placement>> {
    Ok(read_rows::<Placement>(path)?.records)
}

pub(crate) fn unframe_tunnel(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let (Some([5, 0, 1]), Some(length), Some(body)) = (
        bytes.first_chunk::<3>(),
        crate::le::u32(bytes, 3),
        bytes.get(7..),
    ) else {
        return Err(invalid("NPC builder returned an invalid tunnel"));
    };
    if length as usize != body.len() {
        return Err(invalid("NPC builder tunnel length differs"));
    }
    Ok(body.to_vec())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn unknown_event(npc: &VisibleNpc) -> io::Error {
    invalid(format!(
        "NPC spawn {} names live_event {:?}, which event_calendar.json does not define",
        npc.spawn.actor_id,
        npc.live_event.as_deref().unwrap_or_default()
    ))
}

pub type PlayerId = u64;
pub type InstanceId = i32;

/// Position and quaternion carried into the scene transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldPose {
    pub position: [f32; 4],
    pub rotation: [f32; 4],
}

impl WorldPose {
    /// (R) Neutral identity pose for synthetic callers; not a recovered spawn.
    pub const ORIGIN: Self = Self {
        position: [0.0, 0.0, 0.0, 1.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };

    fn is_finite(self) -> bool {
        self.position
            .iter()
            .chain(self.rotation.iter())
            .all(|value| value.is_finite())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceKind {
    Public,
    Dungeon {
        dungeon_id: String,
    },
    Encounter {
        encounter_id: i32,
    },
    /// T872: one house lot. Everyone inside the same lot shares it (`prepare_house_membership`).
    House {
        house_guid: u64,
    },
    /// PB3: one booked party venue (`party_planner`); only its host and guests are let in.
    Party {
        party_guid: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerLocation {
    pub instance_id: InstanceId,
    pub pose: WorldPose,
    pub ready: bool,
}

/// Ordered, already framed application packets for one scene entry.
#[derive(Clone, Debug, PartialEq)]
pub struct EnterSequence {
    pub zone_id: u32,
    pub instance_id: InstanceId,
    pub packets: Vec<Vec<u8>>,
    /// The caller must wait for the client's normal ready/load event before
    /// activating zone-specific gameplay. Encounter packet ordering remains
    /// owned by `EncounterEngine`.
    pub awaits_client_ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldError {
    UnknownZone(u32),
    UnknownInstance(InstanceId),
    UnknownDungeon(String),
    DungeonHasNoZone(String),
    UnknownParent(InstanceId),
    PublicMustBeShared,
    PlayerNotInInstance(PlayerId),
    InvalidPose,
    NumericRange(&'static str),
    WireEncoding(String),
    InstanceIdsExhausted,
}

impl std::fmt::Display for WorldError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownZone(id) => write!(out, "unknown zone {id}"),
            Self::UnknownInstance(id) => write!(out, "unknown instance {id}"),
            Self::UnknownDungeon(id) => write!(out, "unknown dungeon {id}"),
            Self::DungeonHasNoZone(id) => write!(out, "dungeon {id} has no zone mapping"),
            Self::UnknownParent(id) => write!(out, "unknown parent instance {id}"),
            Self::PublicMustBeShared => out.write_str("public instances are keyed by zone"),
            Self::PlayerNotInInstance(id) => write!(out, "player {id} is not in that instance"),
            Self::InvalidPose => out.write_str("pose contains a non-finite component"),
            Self::NumericRange(field) => write!(out, "{field} is outside the wire range"),
            Self::WireEncoding(message) => out.write_str(message),
            Self::InstanceIdsExhausted => out.write_str("instance id space is exhausted"),
        }
    }
}

impl std::error::Error for WorldError {}

#[derive(Clone, Debug)]
pub struct ZoneInstance {
    pub id: InstanceId,
    pub zone_id: u32,
    pub kind: InstanceKind,
    pub parent: Option<InstanceId>,
    pub members: BTreeSet<PlayerId>,
    /// NPC definitions are copied from the zone's content rows at creation.
    pub npc_spawns: Vec<ContentNpcSpawn>,
    pub empty_since_ms: Option<u64>,
    ready_members: BTreeSet<PlayerId>,
}

pub struct World {
    // (R) Single-writer combat state; never part of SharedWorld::clone.
    fields: BTreeMap<InstanceId, crate::encounter::SharedFieldState>,
    /// Fields whose tick faulted, each with the sessions that were ready in it at that moment and
    /// the players who have been told.
    frozen_fields: BTreeMap<InstanceId, (BTreeSet<crate::players::SessionId>, BTreeSet<PlayerId>)>,
    // (R) Pristine per-zone populations used to initialize private instances.
    field_seeds: BTreeMap<u32, crate::encounter::SharedFieldState>,
    // (R) Committed action deltas wait for the 20 Hz writer, bounded by the
    // admitted-session combat budgets and the 64-row field content limit.
    field_packets: BTreeMap<InstanceId, Vec<Vec<u8>>>,
    zones: BTreeMap<u32, Zone>,
    npcs_by_zone: BTreeMap<u32, Vec<ContentNpcSpawn>>,
    dungeons: BTreeMap<String, Dungeon>,
    instances: BTreeMap<InstanceId, ZoneInstance>,
    public_instances: BTreeMap<u32, InstanceId>,
    players: BTreeMap<PlayerId, PlayerLocation>,
    // (R) This process-local counter is not a durable retail allocator.
    next_instance_id: InstanceId,
    // (R) Empty private instances use a local grace interval.
    empty_instance_grace_ms: u64,
    // (R) Kills whose big-heart group heal was already given (W158); bounded.
    // The instance is part of the key because seeded instances reuse the same
    // authored enemy GUID, so guid+ms alone can be two real kills.
    group_heals: std::collections::VecDeque<(InstanceId, u64, u64)>,
    // T440: outstanding group-encounter invites; cleared when a player or a run goes away.
    invites: crate::encounter_invite::Invites,
    // T441: shared battle runs by run instance (the same single-writer rule as `fields`).
    arenas: BTreeMap<InstanceId, crate::encounter::SharedArena>,
    // PB3: booked parties, each in its own `InstanceKind::Party` child; session-only.
    parties: crate::party_planner::Parties,
}

/// (R) Only touched membership data is staged. No packets or world-wide clone.
/// Constructed by World and committed by the single writer after persistence.
pub struct MembershipChange {
    player: PlayerId,
    location: PlayerLocation,
    instance: Option<ZoneInstance>,
    next_instance_id: Option<InstanceId>,
    now_ms: u64,
}

impl MembershipChange {
    pub fn instance_id(&self) -> InstanceId {
        self.location.instance_id
    }
}

impl World {
    pub fn queue_field_packets(&mut self, instance: InstanceId, packets: Vec<Vec<u8>>) {
        self.field_packets
            .entry(instance)
            .or_default()
            .extend(packets);
    }
    /// (R) One big-heart group heal per kill, however many participants picked
    /// up a heart, claimed in the picker's committed instance. Seeded instances
    /// reuse authored enemy GUIDs, so the same (guid, ms) can be two real kills;
    /// the instance is part of the identity. Returns that instance, or `None`
    /// when the player has no committed place or the kill was already claimed.
    /// The last 256 claims are remembered.
    pub fn claim_group_heal(&mut self, player: PlayerId, kill: (u64, u64)) -> Option<InstanceId> {
        let instance = self.players.get(&player)?.instance_id;
        let claim = (instance, kill.0, kill.1);
        if self.group_heals.contains(&claim) {
            return None;
        }
        if self.group_heals.len() >= 256 {
            self.group_heals.pop_front();
        }
        self.group_heals.push_back(claim);
        Some(instance)
    }
    pub fn take_field_packets(&mut self, instance: InstanceId) -> Vec<Vec<u8>> {
        self.field_packets.remove(&instance).unwrap_or_default()
    }
    /// (R) Shared actions never accept an instance ID from a client.
    pub fn field_for_player(
        &self,
        player: PlayerId,
        zone: u32,
    ) -> Option<(InstanceId, &crate::encounter::SharedFieldState)> {
        let location = self.player_location(player)?;
        if !location.ready || self.instance(location.instance_id)?.zone_id != zone {
            return None;
        }
        Some((location.instance_id, self.field(location.instance_id)?))
    }
    pub fn field(&self, instance: InstanceId) -> Option<&crate::encounter::SharedFieldState> {
        self.fields.get(&instance)
    }
    /// PB2: the live field, for a host refresh that must not clone the whole population.
    pub fn field_mut(
        &mut self,
        instance: InstanceId,
    ) -> Option<&mut crate::encounter::SharedFieldState> {
        self.fields.get_mut(&instance)
    }
    pub fn install_field(
        &mut self,
        instance: InstanceId,
        field: crate::encounter::SharedFieldState,
    ) {
        self.fields.insert(instance, field);
    }
    /// (R) Keep a pristine field population for a scene zone. Public instances
    /// receive one copy immediately; private instances receive their own copy
    /// when they are committed, so sessions never share a mutable runtime.
    pub fn install_field_seed(&mut self, zone_id: u32, field: crate::encounter::SharedFieldState) {
        self.field_seeds.insert(zone_id, field);
        if let Some(instance) = self.public_instances.get(&zone_id).copied() {
            self.ensure_field_from_seed(instance);
        }
    }
    /// (R) Lazily initialize this instance from its zone seed. Public and
    /// private instances use the same path; an unknown or unseeded scene is a
    /// no-op so arena/dungeon instances without field content stay untouched.
    pub fn ensure_field_from_seed(&mut self, instance: InstanceId) -> bool {
        if self.fields.contains_key(&instance) {
            return false;
        }
        let Some(row) = self.instances.get(&instance) else {
            return false;
        };
        let Some(seed) = self.field_seeds.get(&row.zone_id) else {
            return false;
        };
        self.fields.insert(instance, seed.clone());
        true
    }
    /// Nothing changes in a frozen field until it is thawed or restarted.
    pub fn freeze_field(&mut self, instance: InstanceId, ready: BTreeSet<crate::players::SessionId>) {
        self.frozen_fields.insert(instance, (ready, BTreeSet::new()));
    }
    /// Who was ready in the field when it froze; `None` while it runs.
    pub fn frozen_field(&self, instance: InstanceId) -> Option<&BTreeSet<crate::players::SessionId>> {
        self.frozen_fields.get(&instance).map(|(ready, _)| ready)
    }
    /// `None` while the field runs, else whether this player is to be told that it stands still:
    /// once for each time it froze.
    pub fn tell_frozen(&mut self, instance: InstanceId, player: PlayerId) -> Option<bool> {
        self.frozen_fields.get_mut(&instance).map(|(_, told)| told.insert(player))
    }
    pub fn thaw_field(&mut self, instance: InstanceId) {
        self.frozen_fields.remove(&instance);
    }
    /// Start a field anew from its zone seed, for one whose tick faulted. Without a seed it stays.
    /// Unclaimed shares of a group kill are lost with it, on purpose: claiming one is part of the
    /// tick that broke, so a share may be the cause and would freeze the new field too.
    pub fn restart_field(&mut self, instance: InstanceId) {
        self.frozen_fields.remove(&instance);
        let zone = self.instances.get(&instance).map(|row| row.zone_id);
        if let Some(seed) = zone.and_then(|zone| self.field_seeds.get(&zone)) {
            self.fields.insert(instance, seed.clone());
            self.field_packets.remove(&instance);
        }
    }
    /// (R) Stable list for one simulation-writer pass over every field instance.
    pub fn field_instances(&self) -> Vec<InstanceId> {
        self.fields.keys().copied().collect()
    }

    /// (R) Live scene descriptors come from Gateway's validated scene route,
    /// not the regional labels in zones.json. NPC startup remains Gateway-owned.
    pub fn runtime() -> Self {
        let mut world = Self::new(
            ContentDb {
                zones: Vec::new(),
                npcs: Vec::new(),
                pois: Vec::new(),
                items: Vec::new(),
                quests: Vec::new(),
                jobs: Vec::new(),
                dungeons: Vec::new(),
                minigames: Vec::new(),
            },
            60_000,
        );
        world
            .register_runtime_zone(Zone {
                id: 0,
                name: String::new(),
                geometry_id: Some(0),
                zone_type: Some(2),
                tutorial: Some(false),
                sky: Some(String::new()),
                source: Vec::new(),
            })
            .expect("constant public scene is valid");
        let public = world
            .make_instance(0, 0, InstanceKind::Public, None, 0)
            .expect("zone 0 is registered just above");
        world.instances.insert(0, public);
        world.public_instances.insert(0, 0);
        world
    }

    pub fn register_runtime_zone(&mut self, zone: Zone) -> Result<(), WorldError> {
        i32::try_from(zone.id).map_err(|_| WorldError::NumericRange("zone id"))?;
        if !self.zones.contains_key(&zone.id) && self.zones.len() >= MAX_RUNTIME_ZONES {
            return Err(WorldError::NumericRange("runtime scene count"));
        }
        self.zones.insert(zone.id, zone);
        Ok(())
    }

    /// (R) Existing targets are supplied only by server-authorized entry paths.
    /// A seeded scene is served by its one shared public instance, whatever its
    /// zone id; an unseeded nonzero scene allocates a solo child (battle,
    /// dungeon and minigame scenes keep their per-entry isolation).
    pub fn prepare_membership(
        &self,
        player: PlayerId,
        zone_id: u32,
        target: Option<InstanceId>,
        pose: WorldPose,
        ready: bool,
        now_ms: u64,
    ) -> Result<MembershipChange, WorldError> {
        if !pose.is_finite() {
            return Err(WorldError::InvalidPose);
        }
        if !self.zones.contains_key(&zone_id) {
            return Err(WorldError::UnknownZone(zone_id));
        }
        let mut instance = None;
        let mut next_instance_id = None;
        let id = if let Some(id) = target {
            let row = self
                .instances
                .get(&id)
                .ok_or(WorldError::UnknownInstance(id))?;
            if row.zone_id != zone_id {
                return Err(WorldError::UnknownZone(zone_id));
            }
            id
        } else if zone_id == 0 || self.field_seeds.contains_key(&zone_id) {
            let (id, staged) = self.stage_public(zone_id, now_ms)?;
            instance = staged;
            id
        } else {
            if !self.instances.contains_key(&0) {
                return Err(WorldError::UnknownParent(0));
            }
            let (id, next) = self.available_instance_id()?;
            instance = Some(self.make_instance(
                id,
                zone_id,
                InstanceKind::Encounter { encounter_id: 0 },
                Some(0),
                now_ms,
            )?);
            next_instance_id = Some(next);
            id
        };
        Ok(MembershipChange {
            player,
            location: PlayerLocation {
                instance_id: id,
                pose,
                ready,
            },
            instance,
            next_instance_id,
            now_ms,
        })
    }

    /// T872 house visits: entering a lot joins the instance already keyed by that house in that
    /// zone, so the owner and their visitors see each other; the first entry stages it. A seeded
    /// scene keeps its public instance (never re-kinded).
    pub fn prepare_house_membership(
        &self,
        player: PlayerId,
        zone_id: u32,
        house_guid: u64,
        pose: WorldPose,
        ready: bool,
        now_ms: u64,
    ) -> Result<MembershipChange, WorldError> {
        let kind = InstanceKind::House { house_guid };
        let existing = (self.instances.values())
            .find(|row| row.zone_id == zone_id && row.kind == kind)
            .map(|row| row.id);
        let mut change = self.prepare_membership(player, zone_id, existing, pose, ready, now_ms)?;
        if let Some(instance) = (change.instance.as_mut())
            .filter(|instance| matches!(instance.kind, InstanceKind::Encounter { .. }))
        {
            instance.kind = kind;
        }
        Ok(change)
    }

    /// Infallible install after save; no other writer may run between prepare/install.
    pub fn commit_membership(&mut self, change: MembershipChange) {
        if let Some(instance) = change.instance {
            if instance.kind == InstanceKind::Public {
                self.public_instances.insert(instance.zone_id, instance.id);
            }
            self.instances.insert(instance.id, instance);
        }
        if let Some(next) = change.next_instance_id {
            self.next_instance_id = next;
        }
        self.leave(change.player, change.now_ms);
        let row = self
            .instances
            .get_mut(&change.location.instance_id)
            .expect("prepared instance remains owned by the single writer");
        row.members.insert(change.player);
        row.empty_since_ms = None;
        self.ensure_field_from_seed(change.location.instance_id);
        let ready = change.location.ready;
        let target = change.location.instance_id;
        self.players.insert(
            change.player,
            PlayerLocation {
                ready: false,
                ..change.location
            },
        );
        // T440/F713: landing in an invite's run answers that invite, in this same install.
        self.invites.forget(change.player, target);
        if ready {
            self.mark_zone_ready(change.player, target)
                .expect("prepared membership matches its ready instance");
        }
    }

    /// Build indexes from a `ContentDb` already accepted by `ContentDb::load`.
    pub fn new(content: ContentDb, empty_instance_grace_ms: u64) -> Self {
        let zones: BTreeMap<_, _> = content.zones.into_iter().map(|row| (row.id, row)).collect();
        let mut npcs_by_zone: BTreeMap<u32, Vec<ContentNpcSpawn>> = BTreeMap::new();
        for npc in content.npcs {
            npcs_by_zone.entry(npc.zone_id).or_default().push(npc);
        }
        let dungeons = content
            .dungeons
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let next_instance_id = zones
            .keys()
            .filter_map(|id| i32::try_from(*id).ok())
            .max()
            .and_then(|max| max.checked_add(1))
            .unwrap_or(1)
            .max(1);

        Self {
            fields: BTreeMap::new(),
            frozen_fields: BTreeMap::new(),
            field_seeds: BTreeMap::new(),
            field_packets: BTreeMap::new(),
            zones,
            npcs_by_zone,
            dungeons,
            instances: BTreeMap::new(),
            public_instances: BTreeMap::new(),
            players: BTreeMap::new(),
            next_instance_id,
            empty_instance_grace_ms,
            group_heals: std::collections::VecDeque::new(),
            invites: Default::default(),
            arenas: BTreeMap::new(),
            parties: Default::default(),
        }
    }

    pub fn invites_mut(&mut self) -> &mut crate::encounter_invite::Invites {
        &mut self.invites
    }

    pub fn parties(&self) -> &crate::party_planner::Parties {
        &self.parties
    }

    pub fn parties_mut(&mut self) -> &mut crate::party_planner::Parties {
        &mut self.parties
    }

    /// T441: the shared battle run this player is a member of, by its run instance. The player
    /// must also stand in that instance, so a stale member row never reaches a stranger's action.
    pub fn arena_of(
        &self,
        player: PlayerId,
    ) -> Option<(InstanceId, &crate::encounter::SharedArena)> {
        let at = self.players.get(&player)?.instance_id;
        let arena = self.arenas.get(&at)?;
        arena.members.contains(&player).then_some((at, arena))
    }

    pub fn arena(&self, instance: InstanceId) -> Option<&crate::encounter::SharedArena> {
        self.arenas.get(&instance)
    }

    pub fn arena_instances(&self) -> Vec<InstanceId> {
        self.arenas.keys().copied().collect()
    }

    pub fn install_arena(&mut self, instance: InstanceId, arena: crate::encounter::SharedArena) {
        self.arenas.insert(instance, arena);
    }

    pub fn remove_arena(&mut self, instance: InstanceId) {
        self.arenas.remove(&instance);
    }

    pub fn player_location(&self, player: PlayerId) -> Option<&PlayerLocation> {
        self.players.get(&player)
    }

    pub fn instance(&self, id: InstanceId) -> Option<&ZoneInstance> {
        self.instances.get(&id)
    }

    pub fn public_instance(&self, zone_id: u32) -> Option<InstanceId> {
        self.public_instances.get(&zone_id).copied()
    }

    /// (R) A seeded scene, and zone 0, has one shared public instance. Reuse
    /// the registered one; otherwise stage it under the scene's own id when
    /// that id is free, or the lowest free id when a private child already
    /// holds it. A private child is therefore never aliased as public space and
    /// a legitimate entry is not refused for a taken id. Zone 0 keeps the
    /// startup id 0. Public ids do not come from `next_instance_id`: that
    /// cursor is seeded above the zone ids and belongs to private children.
    fn stage_public(
        &self,
        zone_id: u32,
        now_ms: u64,
    ) -> Result<(InstanceId, Option<ZoneInstance>), WorldError> {
        if !self.zones.contains_key(&zone_id) {
            return Err(WorldError::UnknownZone(zone_id));
        }
        if let Some(id) = self.public_instances.get(&zone_id).copied() {
            return Ok((id, None));
        }
        let id = if zone_id == 0 {
            0
        } else {
            let derived =
                i32::try_from(zone_id).map_err(|_| WorldError::NumericRange("zone id"))?;
            if self.instance_id_free(derived) {
                derived
            } else {
                self.available_public_id(i32::MAX)?
            }
        };
        Ok((
            id,
            Some(self.make_instance(id, zone_id, InstanceKind::Public, None, now_ms)?),
        ))
    }

    /// One id-uniqueness rule for every instance space: a positive id no live
    /// instance owns and no public scene maps.
    fn instance_id_free(&self, id: InstanceId) -> bool {
        id > 0
            && !self.instances.contains_key(&id)
            && !self.public_instances.values().any(|value| *value == id)
    }

    /// A free id that is also no registered zone's own id, so an allocator
    /// never shadows the scene that id belongs to.
    fn instance_id_available(&self, id: InstanceId) -> bool {
        self.instance_id_free(id)
            && !u32::try_from(id)
                .ok()
                .is_some_and(|zone_id| self.zones.contains_key(&zone_id))
    }

    /// Lowest free public id at or below `max`. Production passes the whole
    /// positive `i32` space; the explicit end keeps the scan total (`1..` would
    /// overflow its `i32` successor at `MAX`) and lets a test reach exhaustion.
    fn available_public_id(&self, max: InstanceId) -> Result<InstanceId, WorldError> {
        (1..=max)
            .find(|id| self.instance_id_available(*id))
            .ok_or(WorldError::InstanceIdsExhausted)
    }

    /// Enter the zone's shared public instance, creating it on first use.
    pub fn enter_public(
        &mut self,
        player: PlayerId,
        zone_id: u32,
        pose: WorldPose,
        now_ms: u64,
    ) -> Result<EnterSequence, WorldError> {
        let (id, instance) = self.stage_public(zone_id, now_ms)?;
        let created = instance.is_some();
        if let Some(instance) = instance {
            self.instances.insert(id, instance);
            self.public_instances.insert(zone_id, id);
        }
        match self.enter_instance(player, id, pose, now_ms) {
            Ok(sequence) => Ok(sequence),
            Err(error) => {
                if created {
                    self.instances.remove(&id);
                    self.public_instances.remove(&zone_id);
                }
                Err(error)
            }
        }
    }

    /// Create one private child. Its content set comes from the requested zone.
    pub fn create_child_instance(
        &mut self,
        parent: InstanceId,
        zone_id: u32,
        kind: InstanceKind,
        now_ms: u64,
    ) -> Result<InstanceId, WorldError> {
        if !self.instances.contains_key(&parent) {
            return Err(WorldError::UnknownParent(parent));
        }
        if kind == InstanceKind::Public {
            return Err(WorldError::PublicMustBeShared);
        }
        if !self.zones.contains_key(&zone_id) {
            return Err(WorldError::UnknownZone(zone_id));
        }
        let id = self.allocate_instance_id()?;
        let instance = self.make_instance(id, zone_id, kind, Some(parent), now_ms)?;
        self.instances.insert(id, instance);
        Ok(id)
    }

    /// Create and enter a dungeon child using its content zone link.
    pub fn enter_dungeon(
        &mut self,
        player: PlayerId,
        parent: InstanceId,
        dungeon_id: &str,
        pose: WorldPose,
        now_ms: u64,
    ) -> Result<EnterSequence, WorldError> {
        let dungeon = self
            .dungeons
            .get(dungeon_id)
            .ok_or_else(|| WorldError::UnknownDungeon(dungeon_id.to_owned()))?;
        let zone_id = dungeon
            .zone_id
            .ok_or_else(|| WorldError::DungeonHasNoZone(dungeon_id.to_owned()))?;
        let id = self.create_child_instance(
            parent,
            zone_id,
            InstanceKind::Dungeon {
                dungeon_id: dungeon_id.to_owned(),
            },
            now_ms,
        )?;
        match self.enter_instance(player, id, pose, now_ms) {
            Ok(sequence) => Ok(sequence),
            Err(error) => {
                self.instances.remove(&id);
                Err(error)
            }
        }
    }

    /// Prepare every packet before changing membership. A build error leaves
    /// the player's previous instance and pose intact.
    pub fn enter_instance(
        &mut self,
        player: PlayerId,
        target: InstanceId,
        pose: WorldPose,
        now_ms: u64,
    ) -> Result<EnterSequence, WorldError> {
        let instance = self
            .instances
            .get(&target)
            .ok_or(WorldError::UnknownInstance(target))?;
        let zone = self
            .zones
            .get(&instance.zone_id)
            .ok_or(WorldError::UnknownZone(instance.zone_id))?;
        // (R) A first zone-0 entry follows the existing login path (43 details
        // without op31); every other entry is a scene transition.
        let include_begin_zoning = self.players.contains_key(&player) || instance.zone_id != 0;
        let sequence = build_sequence(zone, instance, pose, include_begin_zoning)?;

        if let Some(previous) = self.players.get(&player).cloned() {
            if let Some(old) = self.instances.get_mut(&previous.instance_id) {
                old.members.remove(&player);
                old.ready_members.remove(&player);
                if old.members.is_empty() {
                    old.empty_since_ms = Some(now_ms);
                }
            }
        }
        let instance = self
            .instances
            .get_mut(&target)
            .ok_or(WorldError::UnknownInstance(target))?;
        instance.members.insert(player);
        instance.ready_members.remove(&player);
        instance.empty_since_ms = None;
        self.players.insert(
            player,
            PlayerLocation {
                instance_id: target,
                pose,
                ready: false,
            },
        );
        // (R) Every entry path into a seeded instance gets its own runtime, not
        // just `commit_membership`; unseeded arena/dungeon instances stay inert.
        self.ensure_field_from_seed(target);
        Ok(sequence)
    }

    /// Mark the client's zone load complete. Returns true when all current
    /// instance members are ready; the encounter engine owns its wire burst.
    pub fn mark_zone_ready(
        &mut self,
        player: PlayerId,
        instance_id: InstanceId,
    ) -> Result<bool, WorldError> {
        let location = self
            .players
            .get_mut(&player)
            .ok_or(WorldError::PlayerNotInInstance(player))?;
        if location.instance_id != instance_id {
            return Err(WorldError::PlayerNotInInstance(player));
        }
        let instance = self
            .instances
            .get_mut(&instance_id)
            .ok_or(WorldError::UnknownInstance(instance_id))?;
        instance.ready_members.insert(player);
        location.ready = true;
        // (R) Require every current member; original multi-session policy is unknown.
        Ok(!instance.members.is_empty() && instance.ready_members == instance.members)
    }

    /// Remove one player. Empty instances start their reconstructed grace timer.
    pub fn leave(&mut self, player: PlayerId, now_ms: u64) -> bool {
        let Some(location) = self.players.remove(&player) else {
            return false;
        };
        if let Some(instance) = self.instances.get_mut(&location.instance_id) {
            instance.members.remove(&player);
            instance.ready_members.remove(&player);
            if instance.members.is_empty() {
                instance.empty_since_ms = Some(now_ms);
            }
        }
        true
    }

    /// Destroy empty private instances after the configured `(R)` grace.
    /// (R) Parents remain until their child instances have also been removed.
    pub fn collect_empty_instances(&mut self, now_ms: u64) -> Vec<InstanceId> {
        let mut removed = Vec::new();
        loop {
            let candidates: Vec<_> = self
                .instances
                .values()
                .filter(|instance| {
                    instance.kind != InstanceKind::Public
                        && instance.members.is_empty()
                        && instance.empty_since_ms.is_some_and(|since| {
                            now_ms.saturating_sub(since) >= self.empty_instance_grace_ms
                        })
                        && !self
                            .instances
                            .values()
                            .any(|child| child.parent == Some(instance.id))
                })
                .map(|instance| instance.id)
                .collect();
            if candidates.is_empty() {
                break;
            }
            for id in candidates {
                self.instances.remove(&id);
                self.fields.remove(&id);
                self.frozen_fields.remove(&id);
                self.arenas.remove(&id);
                self.field_packets.remove(&id);
                removed.push(id);
            }
        }
        // T440: an invite lives while both players are placed and the inviter is still in its run.
        self.invites.retain(|invitee, row| {
            now_ms < row.deadline_ms
                && self.players.contains_key(&invitee)
                && self
                    .players
                    .get(&row.inviter)
                    .is_some_and(|at| at.instance_id == row.run)
        });
        removed.sort_unstable();
        removed
    }

    fn make_instance(
        &self,
        id: InstanceId,
        zone_id: u32,
        kind: InstanceKind,
        parent: Option<InstanceId>,
        now_ms: u64,
    ) -> Result<ZoneInstance, WorldError> {
        if !self.zones.contains_key(&zone_id) {
            return Err(WorldError::UnknownZone(zone_id));
        }
        Ok(ZoneInstance {
            id,
            zone_id,
            kind,
            parent,
            members: BTreeSet::new(),
            npc_spawns: self.npcs_by_zone.get(&zone_id).cloned().unwrap_or_default(),
            empty_since_ms: Some(now_ms),
            ready_members: BTreeSet::new(),
        })
    }

    fn allocate_instance_id(&mut self) -> Result<InstanceId, WorldError> {
        let (id, next) = self.available_instance_id()?;
        self.next_instance_id = next;
        Ok(id)
    }

    fn available_instance_id(&self) -> Result<(InstanceId, InstanceId), WorldError> {
        // (R) Retained empty children also count toward the M4 instance bound.
        if self
            .instances
            .values()
            .filter(|row| row.kind != InstanceKind::Public)
            .count()
            >= MAX_PRIVATE_INSTANCES
        {
            return Err(WorldError::InstanceIdsExhausted);
        }
        let mut next = self.next_instance_id;
        loop {
            let id = next;
            next = id.checked_add(1).ok_or(WorldError::InstanceIdsExhausted)?;
            if self.instance_id_available(id) {
                return Ok((id, next));
            }
        }
    }
}

fn build_sequence(
    zone: &Zone,
    instance: &ZoneInstance,
    pose: WorldPose,
    include_begin_zoning: bool,
) -> Result<EnterSequence, WorldError> {
    if !pose.is_finite() {
        return Err(WorldError::InvalidPose);
    }
    // (R) Missing content metadata falls back to the current gateway's zone
    // type and neutral geometry/tutorial/sky values until content is complete.
    let geometry_id = zone.geometry_id.unwrap_or(0);
    let name = zone.name.as_str();
    let sky = zone.sky.as_deref().unwrap_or("");
    let zone_type = zone.zone_type.unwrap_or(2);
    let tutorial = zone.tutorial.unwrap_or(false);
    let mut packets = Vec::new();

    if include_begin_zoning {
        let zone_wire_id =
            i32::try_from(instance.zone_id).map_err(|_| WorldError::NumericRange("zone id"))?;
        let geometry_wire =
            i32::try_from(geometry_id).map_err(|_| WorldError::NumericRange("geometry id"))?;
        let transition = ZoneTransition {
            envelope_flag: 1,
            scene: name.to_owned(),
            type_id: zone_type,
            position: pose.position,
            rotation: pose.rotation,
            sky: sky.to_owned(),
            tutorial,
            // (R) The content schema has no value for this preserved byte.
            unknown: 0,
            // The existing gateway stores op31's Id as CharacterState.zone_id;
            // private instance identity remains server-side.
            id: zone_wire_id,
            // (R) The content model has no update radius; zero preserves the
            // existing typed transition's neutral value.
            update_radius: 0.0,
            geometry_id: geometry_wire,
            // (R) Content has no radius-override field.
            override_update_radius: false,
            // (R) Ask the client to hold the scene transition for its load gate.
            wait_for_zone_ready: true,
        };
        packets.push(
            zone_transition::encode(&transition)
                .map_err(|error| WorldError::WireEncoding(error.to_string()))?,
        );
    }

    packets.push(startup_messages::build_zone_details(&ZoneDetails {
        name,
        zone_type,
        tutorial,
        sky,
        zone_id: instance.zone_id,
        geometry_id,
    }));
    for npc in &instance.npc_spawns {
        packets.push(startup_world::build_add_npc(&to_wire_npc(npc)?));
    }

    Ok(EnterSequence {
        zone_id: instance.zone_id,
        instance_id: instance.id,
        packets,
        awaits_client_ready: true,
    })
}

fn to_wire_npc(npc: &ContentNpcSpawn) -> Result<NpcSpawn, WorldError> {
    let mut row = NpcSpawn {
        actor_id: npc.actor_id,
        name_string_id: i32::try_from(npc.name_string_id)
            .map_err(|_| WorldError::NumericRange("NPC name string id"))?,
        model_id: i32::try_from(npc.model_id)
            .map_err(|_| WorldError::NumericRange("NPC model id"))?,
        ..content_spawn_template()
    };
    // (R) Missing captured transform components use neutral defaults.
    let position_w = npc.transform.position_w.unwrap_or(1.0);
    row.position = [
        npc.transform.position[0],
        npc.transform.position[1],
        npc.transform.position[2],
        position_w,
    ];
    row.rotation = match &npc.transform.rotation {
        Rotation::Quaternion(value) => *value,
        Rotation::Heading(value) => {
            // (R) Conventional yaw-to-quaternion conversion; content reader
            // evidence does not define this crosswalk.
            [0.0, 0.0, (value * 0.5).sin(), (value * 0.5).cos()]
        }
    };
    // (R) A content row without scale uses the neutral unit scale.
    row.scale = npc.transform.scale.unwrap_or(1.0);
    if !row
        .position
        .iter()
        .chain(row.rotation.iter())
        .all(|value| value.is_finite())
        || !row.scale.is_finite()
    {
        return Err(WorldError::InvalidPose);
    }
    // (R) The content schema lacks the rest of 35/2's display, animation,
    // interaction, and unknown fields. `Default` keeps those fields zero/empty.
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(id: u32) -> Zone {
        Zone {
            id,
            name: String::new(),
            geometry_id: Some(0),
            zone_type: Some(2),
            tutorial: Some(false),
            sky: Some(String::new()),
            source: Vec::new(),
        }
    }

    /// Occupy `ids` with private rows; the test does not need players.
    fn occupy(world: &mut World, ids: impl IntoIterator<Item = InstanceId>) {
        for id in ids {
            let mut row = world.instances[&0].clone();
            row.id = id;
            row.kind = InstanceKind::Encounter { encounter_id: 0 };
            world.instances.insert(id, row);
        }
    }

    /// Between the last talk and the closed reward screen the person who leaves still stands
    /// there, and the one who comes after the quest does not yet; there is never nobody.
    #[test]
    fn who_leaves_with_the_last_talk_stays_until_the_quest_is_completed() {
        use crate::quest_engine::{QuestEngine, QuestProgress, QuestStatus};
        const QUEST: u32 = 3_010_022; // three talks
        let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let fresh = QuestEngine::from_split_content(&content, 1, Default::default(), None).unwrap();
        let at = |status, counts: [u32; 3], screen: bool| {
            let mut state = fresh.state().clone();
            state.quests.insert(QUEST, QuestProgress { status, counts: counts.to_vec() });
            state.pending_turnin = screen.then_some(QUEST);
            QuestEngine::from_split_content(&content, 1, Default::default(), Some(state)).unwrap()
        };
        let during = |objectives| QuestGate::During { quest: QUEST, objectives };
        let outside = QuestGate::Outside { unless_quest: QUEST, objectives: vec![3] };
        let after = QuestGate::After { after_completed: QUEST, until_completed: None };

        let talking = at(QuestStatus::Active, [1, 1, 0], false);
        assert!(during(vec![3]).stands(Some(&talking)) && !after.stands(Some(&talking)));
        let screen = at(QuestStatus::Active, [1, 1, 1], true);
        assert!(during(vec![2, 3]).stands(Some(&screen)) && !after.stands(Some(&screen)));
        assert!(!outside.stands(Some(&screen)), "the other half of the pair stays away");
        assert!(!during(vec![2]).stands(Some(&screen)), "an earlier step is over");
        let both = QuestGate::All(vec![during(vec![3]), serde_json::from_str(r#"{"until_completed": 4100009}"#).unwrap()]);
        assert!(both.stands(Some(&screen)) && !both.stands(None), "in a list too");
        assert!(!during(vec![3]).open(Some(&screen)), "a fight of that step does not open again");
        let done = at(QuestStatus::Completed, [1, 1, 1], false);
        assert!(!during(vec![3]).stands(Some(&done)) && after.stands(Some(&done)));
    }

    fn shared_viewer() -> impl FnMut(&NpcVisibility, f32) -> Vec<Vec<u8>> {
        let mut known = BTreeSet::new();
        let mut sent = PassiveDraws::default();
        move |table, x| {
            let (kept, mut packets) = sent.reconcile(table, 0, &known);
            let (wanted, draw) = table.shared_view(0, [x, 0., 0.], &[], &kept).unwrap();
            let added: Vec<_> = wanted.difference(&kept).copied().collect();
            sent.commit(Some(table), 0, &wanted, &added);
            known = wanted;
            packets.extend(draw);
            packets
        }
    }

    #[test]
    fn passive_draws_pickup_regrowth_and_presentation_are_local_to_the_node() {
        let mut table = NpcVisibility::default();
        let mut view = shared_viewer();
        let show = |table: &mut NpcVisibility| {
            table.add_static_actor(2, "Node", 0, 2, [1., 0., 0.], 0);
        };
        table.add_static_actor(1, "Board", 0, 1, [0.; 3], 0);
        show(&mut table);
        let first = view(&table, 0.);
        assert_eq!(first.len(), 2);
        assert!(view(&table, 0.).is_empty());
        let remove = crate::encounter::SharedFieldState::removal(2);
        table.remove(2);
        assert_eq!(view(&table, 0.), [remove.clone()]);
        show(&mut table);
        assert_eq!(view(&table, 0.), [first[1].clone()]);
        show(&mut table);
        assert!(view(&table, 0.).is_empty(), "same final appearance");

        let cursor = Cursor { id: 3, flag: false };
        table.set_cursor(2, Some(cursor));
        let hover = npc_presentation::encode_cursors(&[(2, cursor)]);
        assert_eq!(
            view(&table, 0.),
            [remove.clone(), first[1].clone(), hover.clone()]
        );
        let marker = Notification {
            kind: 6,
            image_id: 3,
            state: 0,
            name_id: 1,
            subtext_id: -1,
            hide_overhead: true,
            enabled: true,
        };
        table.set_notifications(2, vec![marker]);
        let notify = npc_notifications::encode_add(&[(2, marker)]).unwrap();
        assert_eq!(view(&table, 0.), [remove, first[1].clone(), notify, hover]);
        assert!(view(&table, 0.).is_empty());
    }

    #[test]
    fn passive_draws_placement_reload_redraws_only_the_edited_guid_then_tracks_range() {
        let mut table = NpcVisibility::default();
        let mut view = shared_viewer();
        let mut rows = [1, 2].map(|guid| Placement {
            guid,
            model_id: 1,
            name_string_id: 0,
            name: None,
            position: [0.; 3],
            heading: 0.,
            scale: 1.,
            extra: Default::default(),
        });
        table.replace_placements(&rows).unwrap();
        let first = view(&table, 0.);
        rows[1].position[0] = 60.;
        table.replace_placements(&rows).unwrap();
        let moved = view(&table, 0.);
        assert_eq!(moved.len(), 2);
        assert_eq!(moved[0], crate::encounter::SharedFieldState::removal(2));
        assert_eq!(&moved[1][..12], &first[1][..12], "same AddNpc GUID");
        assert_ne!(moved[1], first[1], "new transform");
        table.replace_placements(&rows).unwrap();
        assert!(view(&table, 0.).is_empty());
        assert_eq!(
            view(&table, 120.),
            [crate::encounter::SharedFieldState::removal(1)]
        );
        assert_eq!(view(&table, 0.), [first[0].clone()]);
    }

    #[test]
    fn a_positioned_row_draws_once_it_has_a_body_whatever_its_placement() {
        let row = |placement: &str, model: u32, name: u32| -> RegionalNpc {
            serde_json::from_value(serde_json::json!({
                "npc_id": 1, "placement": placement, "model_id": model,
                "name_string_id": name, "position": [0.0, 0.0, 0.0],
            }))
            .unwrap()
        };
        assert!(row("poi_anchor", 964, 20671).drawn());
        assert!(row("unanchored", 964, 20671).drawn());
        assert!(
            !row("poi_anchor", 0, 20671).drawn(),
            "no model draws nothing"
        );
        assert!(!row("poi_anchor", 964, 0).drawn(), "no name draws nothing");
        assert!(row("legacy_data", 0, 0).drawn());
        assert!(
            !row("video_index", 964, 20671).drawn(),
            "a video row keeps its confidence floor"
        );
        assert!(
            !row("instance", 964, 20671).drawn(),
            "L1237: a dungeon insider stays out of the world, body and all"
        );
    }

    #[test]
    fn placement_reader_refuses_a_non_regular_file() {
        let dir = std::env::temp_dir().join(format!("osfr-read-placements-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("npc_placements.json")).unwrap();
        let error = read_placements(&dir.join("npc_placements.json")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let _ = fs::remove_dir_all(&dir);
    }

    /// F234 BLOCKER: the public-id probe used to be an unbounded `1..` scan
    /// whose `ok_or` was dead, so the documented refusal could never happen and
    /// the `i32` successor overflowed at the top. The scan must end at `max`.
    #[test]
    fn the_public_id_scan_ends_at_its_bound_and_reports_exhaustion() {
        let mut world = World::runtime();
        occupy(&mut world, 1..=3);
        assert_eq!(
            world.available_public_id(3),
            Err(WorldError::InstanceIdsExhausted),
            "the scan must end at its bound, not borrow an id above it"
        );
        assert_eq!(world.available_public_id(4), Ok(4));
    }

    /// The public fallback and the private cursor share one availability
    /// predicate: a registered zone's own id stays free for that zone's public
    /// instance, and neither allocator shadows it.
    #[test]
    fn allocated_ids_keep_every_registered_zone_id_free() {
        let mut world = World::runtime();
        world.register_runtime_zone(zone(1)).unwrap();
        assert_eq!(world.available_public_id(4), Ok(2));
        assert_eq!(world.available_instance_id(), Ok((2, 3)));
        assert!(
            world.instance_id_free(1),
            "the zone may still take its own id for its public instance"
        );
    }

    /// A realm that stays up opens far more than 16 scenes: there are 58 dungeon scenes alone,
    /// plus houses and arenas. A lower bound locked everyone out of every new scene, without a
    /// word, until the server restarted.
    #[test]
    fn a_long_running_realm_keeps_opening_new_scenes() {
        let mut world = World::runtime();
        for id in 1..=1_000 {
            world.register_runtime_zone(zone(id)).unwrap();
            let change = world
                .prepare_membership(1, id, None, WorldPose::ORIGIN, false, u64::from(id) * 1_000)
                .unwrap();
            world.commit_membership(change);
            world.collect_empty_instances(u64::from(id) * 1_000);
        }
        assert!(world.instances.len() < 100, "empty scenes are still collected");
    }

    /// Every session of a full realm can be in a dungeon or house of its own.
    #[test]
    fn every_player_of_a_full_realm_can_have_a_private_scene() {
        let mut world = World::runtime();
        world.register_runtime_zone(zone(7)).unwrap();
        for player in 1..=1_024 {
            let change = world
                .prepare_membership(player, 7, None, WorldPose::ORIGIN, false, 0)
                .unwrap();
            world.commit_membership(change);
        }
        assert_eq!(world.instances.len(), 1_025);
    }

    /// T872: the owner and a visitor of one lot share its instance; another lot of the same
    /// scene gets its own.
    #[test]
    fn one_house_is_one_instance_and_two_houses_are_two() {
        let mut world = World::runtime();
        world.register_runtime_zone(zone(7)).unwrap();
        let enter = |world: &mut World, player: PlayerId, house: u64| {
            let change = world
                .prepare_house_membership(player, 7, house, WorldPose::ORIGIN, false, 0)
                .unwrap();
            let id = change.instance_id();
            world.commit_membership(change);
            id
        };
        let owner = enter(&mut world, 1, 0xA);
        let visitor = enter(&mut world, 2, 0xA);
        let other = enter(&mut world, 3, 0xB);
        assert_eq!(owner, visitor, "one lot, one instance");
        assert_ne!(owner, other, "another lot is another instance");
        assert_eq!(
            world.instances[&owner].kind,
            InstanceKind::House { house_guid: 0xA }
        );
        assert_eq!(world.instances[&owner].members.len(), 2);
    }
}
