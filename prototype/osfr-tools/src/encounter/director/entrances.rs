//! The actors a player clicks to open a dungeon or a battle (`entrances.json`): a dungeon's door
//! at its point of interest, a wandering battle's starter creature, and the scene each one runs
//! in. Piece `combat-jobs` (entrances).
//!
//! Every entrance becomes one more starter of the battle list `field_battles.json` fills, so the
//! click (26/8), the start card (41/114, then 41/107), Go (41/108), the level and prize gates,
//! the shared view and the group invite are the ones the 11 battle markers already use.
//!
//! - `fight` names a `field_battles.json` row: the entrance runs that battle under its own
//!   encounter id, and counts as it for quests. With `enter_scene` the battle is set down in the
//!   entrance's scene; without it the battle keeps its own arena.
//! - `fight` names a `fights/<id>.json` file: several wandering starters can share the
//!   same fight and quest credit. The fight's own `place` decides the scene.
//! - No such fight is loaded: the actor stands closed. A click answers with the client's own
//!   refusal (41/4) and nothing can begin.
//!
//! As captured (p12.pcap, 2014-03-31) a click went 26/8, 26/9 with one "Fight" entry, 26/10,
//! then 41/120 "Your job has been switched..." and straight into the zone load. `launch` picks
//! that form (`direct`) or the waiting card with Go (`offer`), the form with native proof.
use super::*;
use serde_json::{Value, json};

pub const FILE: &str = "entrances.json";
const MAX_BYTES: u64 = 512 * 1024;
const MAX_ROWS: usize = 256;
/// Guids of the enemies of a battle run through an entrance: one block per encounter id, clear
/// of every authored guid (the loader checks).
const ENEMY_GUIDS: u64 = 0x454E_0000_0000_0000;

/// What a click does once the gates pass.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Launch {
    /// The waiting start card; Go begins.
    #[default]
    Offer,
    /// The one-entry "Fight" menu the client picks by itself; its 26/10 begins.
    Direct,
}

/// The single menu entry of the captured 26/9: event, icon, name, type, then the encounter.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FightMenu {
    pub event_id: i32,
    pub icon_id: i32,
    pub name_id: i32,
    pub entry_type: i32,
}

/// One scene a fight runs in: the zone row the client is sent.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub scene: String,
    pub zone_id: u32,
    pub sky: String,
    pub geometry_id: i32,
    pub arrive: [f32; 3],
    pub exit_door: [f32; 3],
    /// (R) Where a battle written for another arena is set down: the middle of its enemies.
    pub stage: [f32; 3],
    #[serde(default)]
    pub source: Vec<Value>,
}

impl Scene {
    /// The arrival faces the way the clearing's row does (no rotation), the only form loaded
    /// natively so far.
    pub fn zone(&self) -> ZoneTransition {
        ZoneTransition {
            zone_id: self.zone_id,
            name: self.scene.clone(),
            sky: self.sky.clone(),
            geometry_id: self.geometry_id,
            position: self.arrive,
            rotation: [0.0; 3],
            tutorial: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntranceKind {
    Door,
    Starter,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entrance {
    pub id: String,
    pub kind: EntranceKind,
    pub title: String,
    pub guid: u64,
    /// The id this entrance's own run goes by when `fight` is a `field_battles.json` row, and
    /// while it stands closed.
    pub encounter_id: u32,
    pub name: String,
    pub name_id: i32,
    pub model_id: i32,
    pub scale: f32,
    pub at: [f32; 3],
    pub heading: f32,
    /// 0 stands still: a door, and a starter drawn as its den or hut (the owner, rc-0137).
    pub roam: f32,
    pub fight: Option<u32>,
    /// The battle a fight file's run still counts as for quests, kills and results (a door
    /// whose `field_battles.json` row was replaced by the dungeon's own fight).
    #[serde(default)]
    pub counts_as: Option<u32>,
    /// Route an opening defeat stage through this door instead of spawning its world enemies.
    #[serde(default)]
    pub replaces_stage: Option<u32>,
    pub scene: Option<String>,
    #[serde(default)]
    pub enter_scene: bool,
    /// EV: an `event_calendar.json` key; the entrance stands only while that event runs.
    #[serde(default)]
    pub live_event: Option<String>,
    /// Per-player journal gate for a story encounter.
    pub quest_gate: Option<crate::world::QuestGate>,
    /// Replace this regional NPC with the starter for the viewer's open dungeon objective.
    /// Several routes may share an NPC, never a wire guid.
    #[serde(default)]
    pub quest_starter: Option<u64>,
    #[serde(default)]
    pub source: Vec<Value>,
}

/// An entrance the file lists but does not place, with its reason.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Held {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    schema_version: u32,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub launch: Launch,
    pub fight_menu: FightMenu,
    /// Text of the 41/120 sent when the entry switched the player's job.
    pub job_switch_text_id: i32,
    /// Text of the 41/4 a closed entrance answers with.
    pub closed_text_id: i32,
    /// The marker every entrance shows, closed ones too: the client offers the click and press X
    /// only on an actor with this kind-3 row (L1233, A52). A row whose `name_id` is 0 takes the
    /// actor's own.
    #[serde(default)]
    combat_marker: Option<Notification>,
    #[serde(default)]
    pub source: Vec<Value>,
    pub scenes: Vec<Scene>,
    pub entrances: Vec<Entrance>,
    #[serde(default)]
    pub held: Vec<Held>,
}

impl Table {
    /// `<directory>/entrances.json`, checked; `None` without the file (no entrances).
    ///
    /// # Errors
    /// A file that is too large, does not parse or breaks a rule below, as
    /// `entrances.json: <row>: <reason>`.
    pub fn load(directory: &Path) -> io::Result<Option<Self>> {
        let path = directory.join(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let refuse = |why: &str| invalid(&format!("{FILE}: {why}"));
        if fs::metadata(&path)?.len() > MAX_BYTES {
            return Err(refuse("file too large"));
        }
        let table: Self =
            serde_json::from_slice(&fs::read(&path)?).map_err(|e| refuse(&e.to_string()))?;
        table.check().map_err(|why| refuse(&why))?;
        Ok(Some(table))
    }

    pub fn scene(&self, name: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.scene == name)
    }

    fn check(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("schema_version must be 1".into());
        }
        if self.scenes.len() > MAX_ROWS || self.entrances.len() > MAX_ROWS {
            return Err(format!("at most {MAX_ROWS} scenes and entrances"));
        }
        let menu = self.fight_menu;
        if self.job_switch_text_id <= 0
            || self.closed_text_id <= 0
            || menu.event_id <= 0
            || menu.name_id <= 0
        {
            return Err("the text and menu ids must be positive".into());
        }
        if let Some(why) = self.combat_marker.and_then(|row| row.validate()) {
            return Err(format!("combat_marker: {why}"));
        }
        let mut names = BTreeSet::new();
        for scene in &self.scenes {
            if validate_zone(&scene.zone()).is_err()
                || scene.zone_id == 0
                || !valid_position(scene.exit_door)
                || !valid_position(scene.stage)
                || !names.insert(scene.scene.as_str())
            {
                return Err(format!(
                    "scene {}: not a valid, unique zone row",
                    scene.scene
                ));
            }
        }
        let (mut ids, mut guids, mut encounters) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for row in &self.entrances {
            let fresh = ids.insert(row.id.as_str())
                && guids.insert(row.guid)
                && encounters.insert(row.encounter_id);
            if !fresh
                || row.id.is_empty()
                || row.guid <= 1
                || row.encounter_id == 0
                || row.encounter_id >= 1 << 24
                || row.model_id <= 0
                || row.name_id <= 0
                || row.name.is_empty()
                || row.name.len() > 120
                || row.name.chars().any(char::is_control)
                || !valid_position(row.at)
                || !(row.scale > 0.0 && row.scale <= 20.0)
                || !row.heading.is_finite()
                || !(0.0..=50.0).contains(&row.roam)
                || (row.quest_gate.is_some() && row.roam != 0.0)
            {
                return Err(format!("{}: not a valid, unique actor", row.id));
            }
            if let Some(npc) = row.quest_starter {
                if npc <= 1 || row.kind != EntranceKind::Starter || row.fight.is_none()
                    || row.counts_as.is_some() || row.roam != 0.0
                    || self.entrances.iter().any(|e| e.guid == npc)
                {
                    return Err(format!("{}: quest_starter needs a distinct NPC and a fixed starter with its own fight", row.id));
                }
            }
            if row.scene.as_deref().is_some_and(|s| !names.contains(s)) {
                return Err(format!("{}: its scene has no row", row.id));
            }
            if row.enter_scene && row.scene.is_none() {
                return Err(format!("{}: enter_scene needs a scene", row.id));
            }
        }
        Ok(())
    }
}

/// What the engine keeps of one placed entrance, by its actor's guid.
#[derive(Clone, Copy, Debug)]
struct Door {
    encounter: u32,
    open: bool,
    heading: f32,
    scale: f32,
    fixed: bool,
}

/// The placed entrances (`FightState::doors`). Empty without the file.
#[derive(Clone, Debug, Default)]
pub struct Doors {
    table: Option<Table>,
    rows: BTreeMap<u64, Door>,
    /// (replaced NPC, starter guid, runtime encounter), in content order.
    quest_starters: Vec<(u64, u64, u32)>,
    /// An entrance's own encounter id to the `field_battles.json` battle it runs.
    counts_as: BTreeMap<u32, u32>,
    replaced_stages: BTreeSet<u32>,
}

impl Doors {
    /// A saved outdoor defeat stage now played through a door must not spawn a second target.
    pub(in crate::encounter) fn world_stage(&self, stage: u32) -> u32 {
        if self.replaced_stages.contains(&stage) { 0 } else { stage }
    }

    /// A fight file that names one of the table's scenes and carries no sky of its own takes
    /// the scene row's sky and geometry id.
    pub(in crate::encounter) fn complete(&self, zone: ZoneTransition) -> ZoneTransition {
        match &self.table {
            Some(table) => table.complete(zone),
            None => zone,
        }
    }

    /// The fight an encounter id is for quests, kills and results.
    pub(in crate::encounter) fn fight(&self, encounter: u32) -> u32 {
        self.counts_as.get(&encounter).copied().unwrap_or(encounter)
    }

    /// A `field_battles.json` row an entrance runs under its own id or counts as: the entrance
    /// stands for it in the world (rc-0136: the Troll Summoner stood twice, the row's own
    /// marker beside the captured entrance). A battle whose own spawner is an entrance stands
    /// for itself: a second starter spot that counts as it does not hide it (A72 B5).
    pub(in crate::encounter) fn replaces(&self, battle: &FieldBattle) -> bool {
        battle.field_only || (!self.rows.contains_key(&battle.spawner.guid)
            && self.counts_as.values().any(|&old| old == battle.id))
    }

    /// The battles whose own spawner the world draws: all but a row an entrance stands for. A
    /// hidden row still runs (its entrance, quest pins and old clicks reach it).
    pub(in crate::encounter) fn drawn<'a>(
        &'a self,
        battles: &'a [FieldBattle],
    ) -> impl Iterator<Item = &'a FieldBattle> + 'a {
        battles.iter().filter(|b| !self.replaces(b))
    }

    /// A starter that stands or opens by the viewer's own journal. The shared world must not
    /// draw it for everybody or answer its clicks.
    pub(in crate::encounter) fn personal(&self, guid: u64) -> bool {
        self.table.as_ref().is_some_and(|table| table.entrances.iter().any(|row| {
            row.guid == guid && (row.quest_gate.is_some() || row.quest_starter.is_some())
        }))
    }

    /// An actor that never walks (a door).
    pub(in crate::encounter) fn fixed(&self, guid: u64) -> bool {
        self.rows.get(&guid).is_some_and(|door| door.fixed)
    }

    /// Heading and scale of an entrance's actor.
    pub(in crate::encounter) fn pose(&self, guid: u64) -> Option<(f32, f32)> {
        self.rows.get(&guid).map(|door| (door.heading, door.scale))
    }
}

impl Table {
    fn complete(&self, mut zone: ZoneTransition) -> ZoneTransition {
        if let Some(scene) = self.scene(&zone.name).filter(|_| zone.sky.is_empty()) {
            zone.sky.clone_from(&scene.sky);
            if zone.geometry_id == 0 {
                zone.geometry_id = scene.geometry_id;
            }
        }
        zone
    }
}

/// 41/4 EncounterLaunchFailed: the 12-byte encounter header and one text id, shown as a system
/// message (client reader `00a9ec30`, dispatcher `00aa36c0` case 4, which also drops a pending
/// offer).
fn launch_failed(id: u32, instance: i32, text_id: i32) -> Vec<u8> {
    let mut b = encounter_header(4, id, instance);
    b.extend(text_id.to_le_bytes());
    b
}

/// 41/120 EncounterParticipantMessage: header, text id, the player's guid and a name the text
/// may quote as `invited_player` (client reader `00a9cf90`, dispatcher `00aa36c0` case 0x78).
fn participant_message(id: u32, instance: i32, text_id: i32, player: u64) -> Vec<u8> {
    let mut b = encounter_header(120, id, instance);
    b.extend(text_id.to_le_bytes());
    b.extend(player.to_le_bytes());
    b.extend(0_u32.to_le_bytes());
    b
}

/// 26/9 with the captured single entry (event, icon, name, type, the encounter); the client
/// picks a lone entry by itself and answers 26/10.
fn fight_menu(guid: u64, name: &str, menu: FightMenu, encounter: u32) -> Vec<u8> {
    let mut b = header(26, 9);
    b.extend(guid.to_le_bytes());
    b.push(1);
    b.extend(1_i32.to_le_bytes());
    let entry = [
        menu.event_id,
        menu.icon_id,
        menu.name_id,
        menu.entry_type,
        encounter as i32,
        0,
        0,
    ];
    for v in entry {
        b.extend(v.to_le_bytes());
    }
    b.extend((name.len() as u32).to_le_bytes());
    b.extend(name.bytes());
    b.extend([1, 0]);
    b
}

/// (R) Set a roster written for another arena down around `stage`, keeping its shape.
fn set_down(enemies: &mut [Actor], stage: [f32; 3]) {
    let n = enemies.len().max(1) as f32;
    let mut middle = [0.0_f32; 3];
    for actor in enemies.iter() {
        for (sum, v) in middle.iter_mut().zip(actor.position) {
            *sum += v / n;
        }
    }
    for actor in enemies {
        for axis in 0..3 {
            actor.position[axis] += stage[axis] - middle[axis];
        }
    }
}

impl EncounterEngine {
    /// Place every entrance of `<directory>/entrances.json` as a starter. The battle file's
    /// load ends with this (a reload too), because an entrance may run one of its rows.
    ///
    /// # Errors
    /// A bad file, or a guid or encounter id another actor or encounter already holds.
    pub(in crate::encounter) fn place_entrances(&mut self, directory: &Path) -> io::Result<()> {
        let Some(mut table) = Table::load(directory)? else {
            self.fight_state.doors = Arc::default();
            return Ok(());
        };
        // The provenance and the held list are for tools: a session does not carry them.
        table.note.clear();
        table.source.clear();
        table.held.clear();
        table
            .scenes
            .iter_mut()
            .for_each(|scene| scene.source.clear());
        table
            .entrances
            .iter_mut()
            .for_each(|row| row.source.clear());
        let refuse = |id: &str, why: &str| invalid(&format!("{FILE}: {id}: {why}"));
        let mut guids = self.claimed_guids();
        guids.extend(self.field_sim.enemies.iter().map(|f| f.actor.guid));
        let mut doors = Doors::default();
        let fights = self.fight_state.fights.clone();
        // Fight files that name a scene take its sky.
        for dungeon in &mut Arc::make_mut(&mut self.content).dungeons {
            if fights.get(&dungeon.id).is_some_and(|f| !f.entry.battle_row) {
                dungeon.zone = table.complete(dungeon.zone.clone());
            }
        }
        let file_battles = self.battles.len();
        for row in &table.entrances {
            if !guids.insert(row.guid) {
                return Err(refuse(&row.id, "its guid is taken"));
            }
            let spawner: Actor = serde_json::from_value(json!({
                "guid": row.guid,
                "definition_id": 0,
                "model_id": row.model_id,
                "name_id": row.name_id,
                "name": row.name,
                "texture_alias": "",
                "position": row.at,
                "max_health": 1,
                "damage": 0,
                "boss": false,
                "scale": row.scale,
                "live_event": row.live_event,
            }))
            .map_err(|e| refuse(&row.id, &e.to_string()))?;
            let marker = MarkerSetting::default().resolve(table.combat_marker, row.name_id)?;
            let scene = row.scene.as_deref().and_then(|name| table.scene(name));
            let base = self.battles[..file_battles]
                .iter()
                .find(|b| Some(b.id) == row.fight)
                .cloned();
            let fight = row.fight.and_then(|id| fights.get(&id));
            let dungeon = fight.filter(|f| !f.entry.battle_row).and_then(|f| {
                (self.content.dungeons.iter()).find(|d| d.id == f.id && d.guide.is_none())
            });
            // The id it goes by: a fight file's own, else this entrance's.
            let id = match (&base, dungeon) {
                (None, Some(dungeon)) => dungeon.id,
                _ => row.encounter_id,
            };
            let own_id = base.is_some() || dungeon.is_none();
            if own_id && self.content.dungeons.iter().any(|d| d.id == id) {
                return Err(refuse(&row.id, "its encounter id is taken"));
            }
            if let Some(existing) = self.battles.iter().find(|b| b.id == id) {
                // Only physical sites may differ. Do not let a second actor change
                // a door's eligibility, scene or credit for the same run.
                let shared = !own_id && row.kind == EntranceKind::Starter
                    && table.entrances.iter().any(|other| {
                        other.guid == existing.spawner.guid && other.kind == row.kind
                            && other.fight == row.fight && other.scene == row.scene
                            && other.counts_as == row.counts_as && other.live_event == row.live_event
                            && other.quest_gate == row.quest_gate
                    });
                if !shared {
                    return Err(refuse(&row.id, "its encounter id is taken"));
                }
            }
            let battle = if let Some(base) = base {
                // A `field_battles.json` battle under this entrance's own id.
                let mut enemies = base.enemies.clone();
                let moved = scene.filter(|_| row.enter_scene);
                if let Some(scene) = moved {
                    set_down(&mut enemies, scene.stage);
                }
                for (n, actor) in enemies.iter_mut().enumerate() {
                    actor.guid = ENEMY_GUIDS | (u64::from(row.encounter_id) << 8) | (n as u64 + 1);
                    if !guids.insert(actor.guid) {
                        return Err(refuse(&row.id, "an enemy guid is taken"));
                    }
                }
                let zone = moved.map_or_else(|| base.zone.clone(), Scene::zone);
                let Some(arena) = (self.content.dungeons.iter()).find(|d| d.id == base.id) else {
                    return Err(refuse(&row.id, "its battle has no arena row"));
                };
                let arena = Dungeon {
                    id,
                    zone: zone.clone(),
                    enemies: enemies.clone(),
                    ..arena.clone()
                };
                Arc::make_mut(&mut self.content).dungeons.push(arena);
                doors.counts_as.insert(id, base.id);
                FieldBattle {
                    id,
                    spawner,
                    marker,
                    zone,
                    enemies,
                    ..base
                }
            } else {
                // A fight file's starter, or a closed entrance (no arena row: nothing can
                // begin). The card is the fight's.
                if let Some(old) = row.counts_as.filter(|_| dungeon.is_some()) {
                    doors.counts_as.insert(id, old);
                }
                FieldBattle {
                    field_only: false,
                    id,
                    title_id: dungeon.map_or(0, |d| d.title_id),
                    description_id: dungeon.map_or(0, |d| d.description_id),
                    objective_id: dungeon.map_or(0, |d| d.objective_id),
                    completion_only: false,
                    difficulty: fight.map_or(1, |f| f.difficulty),
                    required_combat_level: fight.map_or(0, |f| f.entry.min_combat_level),
                    spawner,
                    combat_marker: MarkerSetting::default(),
                    marker,
                    zone: dungeon.map_or_else(|| self.content.world.clone(), |d| d.zone.clone()),
                    icon_id: dungeon.map_or(-1, |d| d.icon_id),
                    prizes: dungeon.map_or_else(Vec::new, |d| d.prizes.clone()),
                    wheel_coins: dungeon.map_or(0, |d| d.wheel_coins),
                    drops: (self.fight_state.drops.get(&id).cloned()).unwrap_or_default(),
                    nameplate_image_id: default_battle_icon(),
                    enemies: dungeon.map_or_else(Vec::new, |d| d.enemies.clone()),
                    reward_coins: dungeon.map_or(0, |d| d.reward_coins),
                    source: Value::Null,
                }
            };
            if let Some(stage) = row.replaces_stage {
                if stage == 0 || row.kind != EntranceKind::Door || row.live_event.is_some()
                    || row.quest_gate.is_some()
                    || row.roam != 0.0 || row.fight.is_none() || !doors.replaced_stages.insert(stage)
                {
                    return Err(refuse(&row.id, "replaces_stage needs a unique stage and a permanent, fixed dungeon door"));
                }
                // A closed door (e.g. an incomplete content install) must not restore outdoor
                // aggro. For an installed fight, every old target must still be creditable.
                if !battle.enemies.is_empty() {
                    let mut targets = self.content.world_enemies.iter().filter(|a| a.stages.contains(&stage)).peekable();
                    if targets.peek().is_none() || targets.any(|a| {
                        !battle.enemies.iter().any(|enemy| enemy.definition_id == a.definition_id)
                    }) {
                        return Err(refuse(&row.id, "replaces_stage must keep the stage's defeat targets in the dungeon"));
                    }
                }
            }
            if let Some(npc) = row.quest_starter {
                doors.quest_starters.push((npc, row.guid, battle.id));
            }
            doors.rows.insert(
                row.guid,
                Door {
                    encounter: battle.id,
                    open: !battle.enemies.is_empty(),
                    heading: row.heading,
                    scale: row.scale,
                    fixed: row.roam <= 0.0,
                },
            );
            Arc::make_mut(&mut self.battles).push(battle);
        }
        doors.table = Some(table);
        self.fight_state.doors = Arc::new(doors);
        Ok(())
    }

    pub(crate) fn quest_starters(&self) -> &[(u64, u64, u32)] {
        &self.fight_state.doors.quest_starters
    }

    /// A tracked quest wins a tie at a shared NPC. Otherwise use stable quest order.
    pub(crate) fn quest_route(
        &self,
        npc: u64,
        quests: &crate::quest_engine::QuestEngine,
    ) -> Option<u32> {
        use crate::quest_engine::{ObjectiveKind, QuestStatus};
        let state = quests.state();
        let active = state.quests.iter().filter_map(|(&id, progress)| {
            (progress.status == QuestStatus::Active && Some(id) != state.selected_quest_id)
                .then_some(id)
        });
        state.selected_quest_id.into_iter().chain(active).find_map(|id| {
            quests.current_objectives(id).iter().find_map(|goal| {
                let ObjectiveKind::CompleteDungeon { encounter_id } = goal.kind else {
                    return None;
                };
                self.quest_starters().iter().any(|&(key, _, battle)| {
                    key == npc && battle == encounter_id
                }).then_some(encounter_id)
            })
        })
    }

    /// The placed entrance table (without its provenance and held rows; `Table::load` has
    /// those).
    pub fn entrances(&self) -> Option<&Table> {
        self.fight_state.doors.table.as_ref()
    }

    /// The battles the Games window may start (`activity_portal`, its Battles rows): every open
    /// door first, under the door's own name (the window names a dungeon as its point of
    /// interest does), then every `field_battles.json` row. A door comes first, so a window row
    /// both could run starts the fight the door runs (Bixie Hive: the hive's own fight, not the
    /// clearing row it counts as). Play then starts it through the same gates as the door's Go.
    pub fn portal_battles(&self) -> Vec<crate::activity_portal::Activity> {
        let doors = &self.fight_state.doors;
        let entrances = doors.table.as_ref().map_or(&[][..], |t| &t.entrances[..]);
        let door_rows = (entrances.iter())
            .filter(|row| row.kind == EntranceKind::Door)
            .filter_map(|row| {
                let door = doors.rows.get(&row.guid).filter(|door| door.open)?;
                let battle = self.battles.iter().find(|b| b.id == door.encounter)?;
                Some((battle, u32::try_from(row.name_id).ok()?))
            });
        let field_rows = (self.battles.iter())
            .filter(|b| !b.field_only && self.entrance(b.spawner.guid).is_none())
            .map(|b| (b, u32::try_from(b.title_id).unwrap_or(0)));
        door_rows
            .chain(field_rows)
            .map(|(b, name_id)| crate::activity_portal::Activity {
                id: b.id,
                name_id,
                description_id: u32::try_from(b.description_id).unwrap_or(0),
                // -1 is "no icon" in the battle data; the portal shows image set 0 then.
                icon_id: u32::try_from(b.icon_id).unwrap_or(0),
                difficulty: u32::try_from(b.difficulty).unwrap_or(1),
                required_level: b.required_combat_level,
                kind: crate::activity_portal::Kind::Battle,
            })
            .collect()
    }

    /// The encounter an entrance's actor starts and whether it is open; `None` for any other
    /// guid.
    pub fn entrance(&self, guid: u64) -> Option<(u32, bool)> {
        let door = self.fight_state.doors.rows.get(&guid)?;
        Some((door.encounter, door.open))
    }

    /// On shared quest talkers the combat icon replaces the personal quest
    /// marker only during the challenge. Never add a second world actor.
    pub(crate) fn quest_combat_icon(&self, guid: u64, journal: &crate::quest_engine::QuestEngine) -> Option<i32> {
        let (_, true) = self.entrance(guid)? else { return None };
        let table = self.entrances()?;
        let row = table.entrances.iter().find(|row| row.guid == guid)?;
        let gate = row.quest_gate.as_ref()?;
        if !gate.open(Some(journal)) {
            return None;
        }
        Some(table.combat_marker?.image_id)
    }

    /// Heading and scale of an entrance's actor, for the world's own view of it.
    pub fn entrance_pose(&self, guid: u64) -> Option<(f32, f32)> {
        self.fight_state.doors.pose(guid)
    }

    /// A click on an entrance that does not open the waiting card: the closed answer, or the
    /// "Fight" menu of the straight launch. `None` shows the card.
    pub(in crate::encounter) fn entrance_click(&mut self, guid: u64) -> Option<EncounterOutcome> {
        let doors = self.fight_state.doors.clone();
        let (door, table) = (doors.rows.get(&guid)?, doors.table.as_ref()?);
        let instance = self.next_battle_instance();
        // A new click supersedes the previous linked actor's reach. 41/4 also
        // closes the previous offer on the client, so its Go must expire here.
        self.fight_state.card_from = None;
        let reply = if !door.open {
            self.cancel_battle_card();
            launch_failed(door.encounter, instance, table.closed_text_id)
        } else if table.launch == Launch::Direct {
            let name = (self.battles.iter().find(|b| b.spawner.guid == guid))
                .map_or("", |b| b.spawner.name.as_str());
            self.pending_battle = Some((door.encounter, instance));
            fight_menu(guid, name, table.fight_menu, door.encounter)
        } else {
            return None;
        };
        Some(EncounterOutcome {
            replies: vec![reply],
            ..Default::default()
        })
    }

    /// Roaming skirmishes enter combat like placed entrances, not legacy battle markers.
    pub fn is_entrance_battle(&self, battle: u32) -> bool {
        self.fight_state.doors.rows.values().any(|door| door.encounter == battle)
            || self.battles.iter().any(|b| b.id == battle && b.field_only)
    }

    /// Go has hidden the HUD and opened the hub. A closed-door notice (41/4) alone
    /// cannot dismiss it. Fixed markers instead reopen their retryable card.
    pub(crate) fn dismiss_entrance(&mut self, battle: u32) -> Option<Vec<u8>> {
        if !self.is_entrance_battle(battle) {
            return None;
        }
        let instance = self.next_battle_instance();
        self.retire_battle_instance(instance);
        self.fight_state.dismissed_battle = Some(battle);
        Some(wire::terminate(battle, instance))
    }

    /// 41/124, the start screen closed without Go (`00938fe0`): the encounter and instance Go
    /// would name. The client forgets the game only on the server's 41/121 (`009bd240`); until
    /// then its menu stays in the battle state. The 26/42 it sends first has usually ended the
    /// offer here, so one that already ran out is answered too. A running battle and a newer
    /// offer are left alone, since 41/121 would close those.
    pub(in crate::encounter) fn close_offer(&mut self, inner: &[u8]) -> io::Result<EncounterOutcome> {
        let (12, Some(battle), Some(instance)) =
            (inner.len(), crate::le::u32(inner, 4), crate::le::i32(inner, 8))
        else {
            return Err(invalid("malformed encounter offer cancel"));
        };
        let ours = match self.pending_battle {
            _ if self.active() => false,
            Some(_) => self.pending_battle_matches(inner),
            None => {
                (1..self.next_battle_instance()).contains(&instance)
                    && self.battles.iter().any(|b| b.id == battle)
            }
        };
        if !ours {
            return Ok(EncounterOutcome::default());
        }
        self.cancel_battle_card();
        Ok(EncounterOutcome { replies: vec![wire::terminate(battle, instance)], ..Default::default() })
    }

    /// Whether `inner` is the client's own pick of the "Fight" entry (26/10) on the entrance
    /// whose menu is open: the straight launch's Go.
    pub fn entrance_picked(&self, inner: &[u8]) -> bool {
        let doors = &self.fight_state.doors;
        let Some(table) = doors.table.as_ref().filter(|t| t.launch == Launch::Direct) else {
            return false;
        };
        inner.len() == 16
            && inner.starts_with(&[26, 0, 10, 0])
            && crate::le::i32(inner, 12) == Some(table.fight_menu.event_id)
            && crate::le::u64(inner, 4)
                .and_then(|guid| doors.rows.get(&guid))
                .is_some_and(|door| self.pending_battle.map(|(id, _)| id) == Some(door.encounter))
    }

    /// The 41/120 for an automatic job switch, on every way into a battle. The client says the
    /// job "has been switched because you are entering a combat area" (Global.Text 634, 4595)
    /// and refuses a battle by level only (4189-4191); it has no line that refuses a job.
    pub fn entrance_job_notice(&self, player: u64) -> Option<Vec<u8>> {
        let (id, instance) = self.pending_battle?;
        let table = self.fight_state.doors.table.as_ref()?;
        Some(participant_message(
            id,
            instance,
            table.job_switch_text_id,
            player,
        ))
    }
}
