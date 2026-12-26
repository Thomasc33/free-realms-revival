//! Typed local inventory state and evidenced inventory packet shapes.
//! Private content is prepared from supplied JSON and byte-checked captures.
//!
//! W88 integration: place W84's catalogue.json at CONTENT/item-catalogue.json.
//! Inventory::load merges it automatically; inventory.json rows always win.
//! The existing 35/34 Inventory::handle route uses definition_replies(inner).
//! A lead adding a separate route should forward
//! `out.replies.extend(self.inventory.definition_replies(inner)?);` and leave
//! inventory/save state unchanged. Apply the session's packet/rate budget first.
//! No bulk-ID wire format is inferred: W87 proves one ID per 12-byte request.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

use crate::le;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[path = "inventory_item_table.rs"]
mod item_table;
#[path = "inventory_missing_models.rs"]
pub(crate) mod missing_models;
#[path = "inventory_stand_ins.rs"]
mod stand_ins;
#[path = "inventory_v2_fixes.rs"]
mod v2_fixes;
#[path = "inventory_waiting.rs"]
mod waiting;

/// Occupied stacks one player's bag may hold. `validate_state` rejects a save
/// above it and `grant` refuses a new stack at it.
pub const MAX_ITEMS: usize = 4096;
const MAX_CONTENT: usize = 4 * 1024 * 1024;
/// (R) Encounter content bounds a reward bundle by rows: dungeon `reward_items`
/// at 16 (`src/encounter.rs:1011`) and field-battle `prizes` at 4
/// (`load_field_battles` in `src/encounter/field_content.rs`). `grant_bundle` commits no row
/// cap of its own, so the preflight keeps the wider loader bound as the one deliberate limit.
const MAX_REWARD_BUNDLE: usize = 16;
// Reconstructed resource limits (R), separate from the player-owned item cap.
const MAX_CATALOGUE_FILE: u64 = 128 * 1024 * 1024;
const MAX_CATALOGUE_ROWS: usize = 65_536;
const MAX_CATALOGUE_BYTES: usize = 32 * 1024 * 1024;

#[path = "restoration/piece_081.rs"]
pub mod instance_ids;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RentalState {
    pub expiration: i64,
    pub upsells: i32,
    pub bundle_id: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryItem {
    pub definition_id: i32,
    pub tint: i32,
    pub id: i32,
    pub count: u32,
    pub consumed_count: u32,
    /// Reconstructed startup default is zero for old save snapshots (R).
    #[serde(default)]
    pub stored_count: u32,
    pub last_cast_time: i64,
    pub rental: Option<RentalState>,
    pub ability_count: i32,
    pub activate_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquippedItem {
    pub profile_id: i32,
    pub slot: i32,
    pub item_id: i32,
    pub category: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryState {
    pub coins: u32,
    pub items: Vec<InventoryItem>,
    pub equipment: Vec<EquippedItem>,
    /// Reconstructed allocation metadata; absent in legacy snapshots and never on wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_instance_id: Option<i64>,
}

impl InventoryItem {
    /// P-banking: the units a consume, a recipe or a hand-over may spend; banked ones are not in
    /// the bag.
    pub fn spendable(&self) -> u32 {
        self.count.saturating_sub(self.stored_count)
    }

    /// The item record's last dword in the self data and a 38/2 add. It is the client's stored
    /// count (`008fa4b0` reads it into +0x1c, the InStorage column `00cb1500` case 24), so a
    /// banked stack logs in banked. Saves name it `ability_count` (the community serializer's
    /// guess) and every save from before banking holds 0 there.
    pub fn record_tail(&self) -> i32 {
        match i32::try_from(self.stored_count) {
            Ok(0) => self.ability_count,
            Ok(stored) => stored,
            Err(_) => i32::MAX,
        }
    }
}

/// (R) The bag holds 100 shown stacks. A record whose every unit is banked or applied is not in
/// the bag: the client lists a record only while units are left after its stored and consumed
/// ones (`00a6d9b0`).
pub const BAG_STACKS: usize = 100;

impl InventoryState {
    /// Records the bag shows (units left after the stored and consumed ones).
    pub fn bag_stacks(&self) -> usize {
        let shown = |item: &&InventoryItem| {
            item.count > item.consumed_count.saturating_add(item.stored_count)
        };
        self.items.iter().filter(shown).count()
    }

    /// The record count a reward, a buy or a trade may reach: `BAG_STACKS` shown stacks (or as
    /// many as a legacy save already shows) plus every record the bag does not show.
    pub fn bag_capacity(&self) -> usize {
        let shown = self.bag_stacks();
        shown.max(BAG_STACKS) + (self.items.len() - shown)
    }

    /// The instance in native Weapon slot 7 for `profile`, 0 when the slot is
    /// empty. The one place that names the weapon slot: the cast gate
    /// (`equipped_weapon_for_class`), the toolbar label and the toolbar resend
    /// comparison all read it.
    pub fn equipped_weapon_item(&self, profile: i32) -> i32 {
        self.equipment
            .iter()
            .find(|entry| entry.profile_id == profile && entry.slot == 7)
            .map_or(0, |entry| entry.item_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct InventoryOutcome {
    /// Inner application messages, before the gateway's tunnel wrapper.
    pub replies: Vec<Vec<u8>>,
    pub changed: bool,
    /// T772: each stack a grant added to, as `(instance id, units added)`. Pet adoption items in
    /// this list become pets at once (`PetService::adopt_granted`); a consume or equip leaves it
    /// empty.
    pub granted: Vec<(i32, u32)>,
}

/// Fields from the community-verified ClientItemDefinition serializer.
#[derive(Clone, Copy, Debug)]
pub struct ItemPresentation {
    pub name_id: i32,
    pub description_id: i32,
    pub icon_id: i32,
    pub icon_tint: i32,
    pub item_type: i32,
}

/// Wire offset of the coin purchase price in a serialized item definition: the client reads
/// the seventh dword after the id into object `+0x24` (`008e3760`; Items and Inventory guide
/// step 6) and the merchant stock list displays it (`00cff140` case 27).
const DEFINITION_COIN_PRICE: std::ops::Range<usize> = 28..32;

/// The native member quote is calculated from both fields in the cached row.
#[derive(Clone, Copy)]
pub(crate) struct CoinQuote {
    pub cost: u32,
    pub discount: Option<u32>,
}

impl CoinQuote {
    pub fn differs(self, record: &[u8]) -> bool {
        le::u32(record, DEFINITION_COIN_PRICE.start).is_some_and(|cost| cost != self.cost)
            || self.discount.is_some_and(|discount| {
                member_discount_offset(record).and_then(|at| le::u32(record, at))
                    .is_some_and(|stored| stored != discount)
            })
    }

    // Short legacy definitions are still served by id. Patch only fields
    // they carry; sale_block independently refuses unreadable stock.
    pub fn write(self, record: &mut [u8]) {
        if let Some(field) = record.get_mut(DEFINITION_COIN_PRICE) {
            field.copy_from_slice(&self.cost.to_le_bytes());
        }
        if let Some(discount) = self.discount
            && let Some(at) = member_discount_offset(record)
        {
            record[at..at + 4].copy_from_slice(&discount.to_le_bytes());
        }
    }
}

/// Equip restrictions read from a definition's wire row. Recovered layout:
/// gender usage `+0x68`, members-only `+0x74`, minimum profile rank `+0x84`
/// (Items and Inventory guide, definition table; `00baec20`, `00a142c0`).
/// Checked against the 58,835-row generated catalogue (W138).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Requirement {
    /// 0 any, 1 boys, 2 girls.
    gender: i32,
    members_only: bool,
    min_rank: i32,
}

impl Requirement {
    /// Reads the block after the model and texture strings.
    /// A row too short to carry the block (test stubs) has no restriction.
    fn from_wire(bytes: &[u8]) -> Self {
        let Some(at) = past_model_strings(bytes) else {
            return Self::default();
        };
        match (read(bytes, at), bytes.get(at + 12), read(bytes, at + 26)) {
            (Ok(gender), Some(members), Ok(min_rank)) => Self {
                gender,
                members_only: *members != 0,
                min_rank,
            },
            _ => Self::default(),
        }
    }
}

/// Minimum profile rank of an equipment slot: Star rune 10, Moon rune 20
/// (`EquipmentSlotDefinitions.txt` MIN_PROFILE_RANK; no slot is members-only).
fn slot_min_rank(slot: i32) -> i32 {
    match slot {
        14 => 10,
        15 => 20,
        _ => 0,
    }
}

/// Slots the client's `ProcessProfileSwap` (`00bfb620`) requires before it
/// applies a job outfit. The shipped slot table marks Chest and Legs required;
/// see `notes/Build Guides/Gameplay/Character and Customization.md`.
pub const REQUIRED_PROFILE_SLOTS: [i32; 2] = [3, 4];
/// The weapon or tool in the hand.
const WEAPON_SLOT: i32 = 7;

/// The player facts equip eligibility needs, owned by the gameplay layer.
/// (R) Server-side enforcement: the client only greys out and ignores some
/// requests, and the original server rule was not recovered.
#[derive(Clone, Debug, Default)]
pub struct EquipContext {
    /// Character gender, 1 boy or 2 girl; 0 unknown (no identity yet), not checked.
    pub gender: i32,
    /// Membership active now.
    pub member: bool,
    /// Rank of every unlocked profile, keyed by profile id. A profile that is
    /// absent is not owned: equip and unequip on it are refused.
    pub profile_ranks: BTreeMap<i32, i32>,
    /// "Now" in the unit of `RentalState::expiration` (R: the unit is not
    /// proven). `None` skips the rental expiry check.
    pub rental_now: Option<i64>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Definition {
    id: i32,
    slot: i32,
    class_id: i32,
    default_tint: i32,
    max_stack: i32,
    model: String,
    texture: String,
    tint_alias: String,
    effect: i32,
    wield_type: i32,
    serialized_hex: String,
    sha256: String,
    #[serde(skip)]
    bytes: Vec<u8>,
    #[serde(skip)]
    requirement: Requirement,
}

impl Definition {
    /// Whether `count` of this definition fits one inventory stack. The wire
    /// count is a signed i32; a non-positive `max_stack` means uncapped.
    fn fits_one_stack(&self, count: u32) -> bool {
        count <= i32::MAX as u32 && (self.max_stack <= 0 || count <= self.max_stack as u32)
    }

    fn decode(mut self) -> io::Result<Self> {
        self.bytes = decode_hex(&self.serialized_hex)?;
        if self.bytes.len() < 4
            || self.bytes.len() > 65_536
            || self.bytes[..4] != self.id.to_le_bytes()
            || hash(&self.bytes) != self.sha256
            || self.id <= 0
            || [self.model.len(), self.texture.len(), self.tint_alias.len()]
                .iter()
                .any(|size| *size > 4096)
        {
            return Err(invalid("invalid inventory definition content"));
        }
        self.requirement = Requirement::from_wire(&self.bytes);
        // Keep one wire copy, not its hex and hash as well, for all 58k rows.
        self.serialized_hex = String::new();
        self.sha256 = String::new();
        Ok(self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalogue {
    schema_version: u32,
    #[serde(deserialize_with = "catalogue_definitions")]
    definitions: BTreeMap<i32, Definition>,
}

fn catalogue_definitions<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<i32, Definition>, D::Error> {
    // Stream rows through serde's parser: never hold a JSON DOM or a second
    // vector of all decoded definitions. Source/default tags stay in
    // W84's private file; generated server values remain reconstructed (R).
    struct Rows;
    impl<'de> serde::de::Visitor<'de> for Rows {
        type Value = BTreeMap<i32, Definition>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a bounded item definition array")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut rows: A,
        ) -> Result<Self::Value, A::Error> {
            use serde::de::Error;
            let mut definitions = BTreeMap::new();
            let mut total = 0usize;
            while let Some(definition) = rows.next_element::<Definition>()? {
                if definitions.len() >= MAX_CATALOGUE_ROWS {
                    return Err(A::Error::custom("item catalogue row limit exceeded"));
                }
                let definition = definition.decode().map_err(A::Error::custom)?;
                total += definition.bytes.len(); // bounded row and row count
                if total > MAX_CATALOGUE_BYTES {
                    return Err(A::Error::custom("item catalogue byte limit exceeded"));
                }
                if definitions.insert(definition.id, definition).is_some() {
                    return Err(A::Error::custom("duplicate item catalogue definition"));
                }
            }
            Ok(definitions)
        }
    }
    deserializer.deserialize_seq(Rows)
}

fn load_catalogue(file: File) -> io::Result<BTreeMap<i32, Definition>> {
    let bytes = read_catalogue_file(file)?;
    let catalogue: Catalogue = serde_json::from_slice(&bytes).map_err(invalid)?;
    if catalogue.schema_version != 1 {
        return Err(invalid("unsupported item catalogue"));
    }
    Ok(catalogue.definitions)
}

/// A catalogue or item table file's bytes, bounded by `MAX_CATALOGUE_FILE`.
fn read_catalogue_file(file: File) -> io::Result<Vec<u8>> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_CATALOGUE_FILE {
        return Err(invalid(
            "item catalogue must be a regular file of at most 128 MiB",
        ));
    }
    // One bounded temporary source buffer avoids serde's per-byte Read overhead.
    // Pre-size from metadata so the normal 68 MiB input does not double capacity.
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_CATALOGUE_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CATALOGUE_FILE {
        return Err(invalid("item catalogue exceeds 128 MiB"));
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct Profile {
    id: i32,
    allowed_classes: Vec<i32>,
    slots: Vec<i32>,
}

/// Slots every job has, whatever one captured character's rows held: Accessory 1-3 (8-10), the
/// six rune (flair shard) slots (11-16) and the whole-body costume (17), from the client's
/// `EquipmentSlotDefinitions.txt`. Rune ranks stay in `slot_min_rank`. Owner 2026-11-13:
/// "costumes and flair shards don't work" (the captured lists gave 13 and 17 to one job only).
const SHARED_SLOTS: std::ops::RangeInclusive<i32> = 8..=17;

/// Item classes the client's `ItemClasses.txt` gives to "Any Job" or "All Jobs" (shards,
/// Werewolf, Yo-Yo, Parachute, the All Jobs rows, all-job Freestyle Gear); 9 (Consumable) is
/// never worn. Class 0 names no class (costumes) and fits any job too.
const ANY_JOB_CLASSES: [i32; 8] = [0, 69, 144, 157, 158, 161, 162, 173];

impl Profile {
    /// Whether this job may wear `definition` in `slot`: the item's own slot, a slot the job
    /// has, and a class the job (or every job) allows.
    fn fits(&self, definition: &Definition, slot: i32) -> bool {
        definition.slot == slot && self.has_slot(slot) && self.allows(definition)
    }

    /// A slot the job's captured rows name, or one every job has.
    fn has_slot(&self, slot: i32) -> bool {
        self.slots.contains(&slot) || SHARED_SLOTS.contains(&slot)
    }

    /// A class this job, or every job, may wear.
    fn allows(&self, definition: &Definition) -> bool {
        ANY_JOB_CLASSES.contains(&definition.class_id)
            || self.allowed_classes.contains(&definition.class_id)
    }
}

#[derive(Deserialize)]
struct Span {
    kind: String,
    offset: usize,
    length: usize,
    sha256: String,
    profile_id: i32,
}

#[derive(Deserialize)]
struct Manifest {
    schema_version: u32,
    player_guid: u64,
    default_state: InventoryState,
    #[serde(default)]
    initial_state: Option<InventoryState>,
    profiles: Vec<Profile>,
    spans: Vec<Span>,
    definitions: Vec<Definition>,
    /// Target item -> item lending its model and texture, not its effects or stats.
    #[serde(default)]
    weapon_appearance_sources: BTreeMap<i32, i32>,
}

struct Content {
    player_guid: u64,
    default_state: InventoryState,
    supported_equipment: Vec<EquippedItem>,
    profiles: BTreeMap<i32, Profile>,
    spans: Vec<Span>,
    definitions: BTreeMap<i32, Definition>,
    /// What a player without the files of a pack is sent for its clothes.
    stand_ins: stand_ins::StandIns,
    seen: stand_ins::Seen,
    captured_definition_ids: BTreeSet<i32>,
    initial_state: Option<InventoryState>,
    /// L1243: each weapon (slot 7) class's client wield type, from the definitions.
    weapon_wield: BTreeMap<i32, i32>,
}

impl Content {
    /// No `inventory.json` (T852). No spans, definitions, profiles or default items: the
    /// empty `spans` list is also how `validate_content_state` recognises this case.
    fn empty() -> Self {
        Self {
            player_guid: 0,
            default_state: empty_state(),
            supported_equipment: Vec::new(),
            profiles: BTreeMap::new(),
            spans: Vec::new(),
            definitions: BTreeMap::new(),
            stand_ins: BTreeMap::new(),
            seen: Default::default(),
            captured_definition_ids: BTreeSet::new(),
            initial_state: None,
            weapon_wield: BTreeMap::new(),
        }
    }
}

fn empty_state() -> InventoryState {
    InventoryState {
        coins: 0,
        items: Vec::new(),
        equipment: Vec::new(),
        next_instance_id: None,
    }
}

/// An item's catalogue look (`Inventory::look`).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemLook {
    pub texture: String,
    pub tint_alias: String,
    pub default_tint: i32,
}

#[derive(Clone)]
pub struct Inventory {
    content: Arc<Content>,
    state: InventoryState,
    /// The packs that this player's client has (`stand_ins`). Never saved.
    packs: Option<Arc<BTreeSet<String>>>,
    /// The wearer's player model (`missing_models`), 0 until an identity is applied. Never saved.
    body: i32,
    /// Coins earned through rewards since `take_earned_coins`; sales and staff gifts are not
    /// rewards. Never saved.
    earned: u32,
}

impl Inventory {
    /// The same item catalogue with nobody's bag.
    pub(crate) fn emptied(&self) -> Self {
        Self { content: Arc::clone(&self.content), state: empty_state(), packs: None, body: 0, earned: 0 }
    }
}

/// Parsed content is shared by every session and Coin Store transaction that
/// loads the same files: parsing the generated catalogue (~58k rows) per login
/// or per purchase cost seconds and ~50 MiB each. The key includes each file's
/// size and modification time, so edited content is parsed again.
fn shared_content(directory: &Path) -> io::Result<Arc<Content>> {
    type Key = (PathBuf, Option<[u8; 32]>, Option<[u8; 32]>, [Option<(u64, SystemTime)>; 7]);
    static CACHE: OnceLock<Mutex<HashMap<Key, Arc<Content>>>> = OnceLock::new();
    // inventory.json (~2 MB) is keyed by its content: a same-size rewrite inside
    // one timestamp tick must not return the old definitions. The ~50 MB
    // catalogue keeps the cheap size + time stamp (R: it is generated, not edited).
    const MAX_HASHED: u64 = 64 * 1024 * 1024;
    let inventory = directory.join("inventory.json");
    let digest = fs::metadata(&inventory)
        .ok()
        .filter(|m| m.len() <= MAX_HASHED)
        .and_then(|_| fs::read(&inventory).ok())
        .map(|bytes| <[u8; 32]>::from(Sha256::digest(&bytes)));
    // A policy edit can change one ID without changing file size or mtime. Hash
    // exactly the bytes used on a miss, not a second read after looking up the key.
    let locks = match File::open(directory.join("trade_locks.json")) {
        Ok(file) => Some(read_catalogue_file(file)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let stamp = |name| {
        fs::metadata(directory.join(name))
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)))
    };
    // Standalone item imports must not inherit an unrelated bundled shop.
    let shop_enabled = crate::content::npc_shop_enabled(directory);
    let key = (
        directory.to_path_buf(),
        digest,
        locks.as_deref().map(|bytes| Sha256::digest(bytes).into()),
        [
            stamp("item-catalogue.json"),
            stamp("item-table.json"),
            stamp("item-table-supplement.json"),
            // L1250: the weapon entries come from the job roster and the kits.
            stamp("opening-abilities.json"),
            stamp("weapon_kits.json"),
            if shop_enabled { stamp("stores.json") } else { None },
            stamp(crate::mods::STAND_INS),
        ],
    );
    let cache = CACHE.get_or_init(Default::default);
    if let Some(content) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(content.clone());
    }
    let content = Inventory::parse_content(directory, locks.as_deref(), shop_enabled)?;
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 8 {
        cache.clear(); // a handful of content folders per process; never unbounded
    }
    cache.insert(key, content.clone());
    Ok(content)
}

impl Inventory {
    pub fn load(directory: &Path, state: Option<InventoryState>) -> io::Result<Self> {
        let content = shared_content(directory)?;
        let state = state
            .or_else(|| content.initial_state.clone())
            .unwrap_or_else(|| content.default_state.clone());
        let result = Self { content, state, packs: None, body: 0, earned: 0 };
        result.validate_content_state()?;
        result.warn_undefined_items();
        Ok(result)
    }

    /// T852: the content set has no `inventory.json`. Every saved item instance stays in
    /// `state` but no definition exists, so nothing is visible, grantable or equippable
    /// (the same withholding `warn_undefined_items` already applies). Content cross-checks
    /// are skipped: an empty catalogue proves nothing about a save written against a full one.
    pub fn without_content(state: Option<InventoryState>) -> Self {
        Self {
            content: Arc::new(Content::empty()),
            state: state.unwrap_or_else(empty_state),
            packs: None,
            body: 0,
            earned: 0,
        }
    }

    fn parse_content(
        directory: &Path,
        locks: Option<&[u8]>,
        shop_enabled: bool,
    ) -> io::Result<Arc<Content>> {
        let file = File::open(directory.join("inventory.json"))?;
        if !file.metadata()?.is_file() {
            return Err(invalid("inventory content must be a regular file"));
        }
        let mut bytes = Vec::new();
        file.take((MAX_CONTENT + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_CONTENT {
            return Err(invalid("inventory content exceeds 4 MiB"));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(invalid)?;
        if manifest.schema_version != 1
            || manifest.player_guid == 0
            || manifest.definitions.len() > MAX_ITEMS
            || manifest.profiles.len() > 32
            || manifest.spans.len() != manifest.profiles.len() + 2
        {
            return Err(invalid("unsupported inventory content"));
        }
        Self::validate_state(&manifest.default_state)?;
        let mut definitions: BTreeMap<i32, Definition> = BTreeMap::new();
        for definition in manifest.definitions {
            let definition = definition.decode()?;
            if let Some(previous) = definitions.get(&definition.id) {
                // The captured catalog repeats several byte-identical entries.
                // Conflicting definitions still fail instead of changing meaning.
                if previous != &definition {
                    return Err(invalid("conflicting inventory definition"));
                }
            } else {
                definitions.insert(definition.id, definition);
            }
        }
        let captured_definition_ids: BTreeSet<i32> = definitions.keys().copied().collect();
        // Fixed operator-selected content paths; remote item IDs never become paths. Order is
        // precedence (T877): the lab catalogue fills what `inventory.json` lacks, then the release
        // table fills what both lack, so a lab package keeps its richer rows.
        for name in ["item-catalogue.json", "item-table.json", "item-table-supplement.json"] {
            let file = match File::open(directory.join(name)) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let rows = if name == "item-catalogue.json" {
                load_catalogue(file)?
            } else {
                let (rows, names) = item_table::load(&read_catalogue_file(file)?)?;
                // Only the supplement can translate a missing PC name. Require the original
                // NameId at +4 (008e3760); neither captured rows nor corrected names are replaced.
                for (id, [original, pc]) in names {
                    if name != "item-table-supplement.json" || id <= 0 || original <= 0 || pc <= 0 {
                        return Err(invalid("invalid PC item name override"));
                    }
                    if let Some(row) = definitions.get_mut(&id)
                        && !captured_definition_ids.contains(&id)
                        && le::i32(&row.bytes, 4) == Some(original)
                    {
                        row.bytes[4..8].copy_from_slice(&pc.to_le_bytes());
                    }
                }
                rows
            };
            for (id, definition) in rows {
                definitions.entry(id).or_insert(definition);
            }
            // Apply PC art to the lab catalogue or the supplemented release, never
            // to a capture, a populated icon, or the standalone original table.
            if name != "item-table.json" {
                for &(id, expected_name, image) in crate::pets::PC_PET_IMAGES {
                    if let Some(row) = definitions.get_mut(&id)
                        && !captured_definition_ids.contains(&id)
                        && le::i32(&row.bytes, 4) == Some(expected_name)
                        && le::i32(&row.bytes, 12) == Some(0)
                        && let Some(offset) = past_model_strings(&row.bytes)
                        && le::i32(&row.bytes, offset + 4) == Some(2)
                    {
                        row.bytes[12..16].copy_from_slice(&image.to_le_bytes());
                    }
                }
            }
        }
        if let Some(bytes) = locks {
            item_table::apply_trade_locks(bytes, &mut definitions)?;
        }
        // FRX-21: captured rows outrank the item table, but can carry stale costs.
        // Correct the validated bytes once for login, requests and later grants.
        if shop_enabled {
            let catalogue = crate::coin_shop::StoreCatalogue::load(&directory.join("stores.json"))?;
            for (id, quote) in catalogue.permanent_coin_prices() {
                if let Some(row) = definitions.get_mut(&id) {
                    quote.write(&mut row.bytes);
                }
            }
        }
        let mut profiles = BTreeMap::new();
        for profile in manifest.profiles {
            if profile.id <= 0
                || profile.slots.len() > 64
                || profile.allowed_classes.len() > 1024
                || profiles.insert(profile.id, profile).is_some()
            {
                return Err(invalid("invalid inventory profiles"));
            }
        }
        let initial_state = manifest.initial_state;
        let mut supported_equipment = initial_state
            .as_ref()
            .unwrap_or(&manifest.default_state)
            .equipment
            .clone();
        // A job's slots can outgrow the captured rows, as the Brawler's gloves (slot 6) do.
        for (&profile_id, profile) in &profiles {
            for &slot in &profile.slots {
                let known = |row: &EquippedItem| row.profile_id == profile_id && row.slot == slot;
                if !supported_equipment.iter().any(known) {
                    supported_equipment.push(EquippedItem {
                        profile_id,
                        slot,
                        item_id: 0,
                        category: slot,
                    });
                }
            }
        }
        let mut weapon_wield = BTreeMap::new();
        for definition in definitions.values().filter(|d| d.slot == 7 && d.wield_type > 0) {
            weapon_wield.entry(definition.class_id).or_insert(definition.wield_type);
        }
        prepare_weapons(
            directory,
            &mut definitions,
            &captured_definition_ids,
            &weapon_wield,
            &manifest.weapon_appearance_sources,
        )?;
        let stand_ins = stand_ins::load(directory, &definitions)?;
        let content = Arc::new(Content {
            player_guid: manifest.player_guid,
            default_state: manifest.default_state,
            supported_equipment,
            profiles,
            spans: manifest.spans,
            definitions,
            stand_ins,
            seen: Default::default(),
            captured_definition_ids,
            initial_state,
            weapon_wield,
        });
        let mut end = 13;
        let mut kinds = BTreeSet::new();
        for span in &content.spans {
            let expected = span_bytes(&content.default_state, &span.kind, span.profile_id)?;
            if span.offset < end
                || span.offset > 4 * 1024 * 1024
                || span.length != expected.len()
                || hash(&expected) != span.sha256
                || !kinds.insert((span.kind.clone(), span.profile_id))
            {
                return Err(invalid("invalid proven inventory span"));
            }
            end = span
                .offset
                .checked_add(span.length)
                .ok_or_else(|| invalid("inventory span overflow"))?;
        }
        if !kinds.contains(&("coins".into(), 0))
            || !kinds.contains(&("items".into(), 0))
            || content
                .profiles
                .keys()
                .any(|id| !kinds.contains(&("equipment".into(), *id)))
        {
            return Err(invalid("missing proven inventory span"));
        }
        Ok(content)
    }

    fn warn_undefined_items(&self) {
        let result = self;
        let missing: BTreeSet<_> = result
            .state
            .items
            .iter()
            .filter(|item| !result.content.definitions.contains_key(&item.definition_id))
            .map(|item| item.definition_id)
            .collect();
        if !missing.is_empty() {
            // (R) Preserve these instances in saved state, but withhold them
            // from every startup inventory/equipment packet until definitions exist.
            eprintln!("inventory: withholding undefined owned item definitions {missing:?}");
        }
    }

    /// Sorted, unique (item, name, image set) from the final client records. The
    /// source hex is discarded on decode and never contains PC corrections.
    pub(crate) fn definition_rows(&self) -> impl Iterator<Item = (i32, i32, i32)> + '_ {
        self.content.definitions.values().filter_map(|d| {
            Some((d.id, le::i32(&d.bytes, 4)?, le::i32(&d.bytes, 12)?))
        })
    }

    pub fn state(&self) -> &InventoryState {
        &self.state
    }

    /// Whether the loaded catalogue defines this item id. Read-only helper for
    /// content bindings that must not reference unknown reward definitions.
    pub fn has_definition(&self, definition_id: i32) -> bool {
        self.content.definitions.contains_key(&definition_id)
    }

    /// The item Class, which says what a vehicle part fits; `None` when it is not defined.
    pub fn definition_class(&self, definition_id: i32) -> Option<i32> {
        Some(self.content.definitions.get(&definition_id)?.class_id)
    }

    /// (R) Only slotted player gear has a verified vendor job requirement. A matching
    /// attachment default and icon identify the dye; an icon alone is not a grant color.
    pub(crate) fn vendor_gear(&self, id: i32) -> Option<(i32, i32)> {
        let row = self.content.definitions.get(&id)?;
        let presentation = self.presentation(id).ok()?;
        if row.slot <= 0 || presentation.item_type != 1 {
            return None;
        }
        let tint = if row.default_tint == presentation.icon_tint {
            row.default_tint.max(0)
        } else {
            0
        };
        Some((row.requirement.min_rank, tint))
    }

    /// Buying checks the job's class list, not the slots in its captured outfit.
    pub(crate) fn vendor_class_allowed(&self, id: i32, profile: i32) -> bool {
        self.content.profiles.get(&profile).is_some_and(|job| {
            self.content.definitions.get(&id).is_some_and(|row| job.allows(row))
        })
    }

    /// L933: the equipment slot the catalogue puts this item in; `None` when it is not defined.
    pub fn definition_slot(&self, definition_id: i32) -> Option<i32> {
        Some(self.content.definitions.get(&definition_id)?.slot)
    }

    /// L953: who may wear this item (0 anyone, 1 boys, 2 girls); `None` when it is not defined.
    pub fn definition_gender(&self, definition_id: i32) -> Option<i32> {
        Some(
            self.content
                .definitions
                .get(&definition_id)?
                .requirement
                .gender,
        )
    }

    /// Whether a character of `gender` receives this reward item: a boys' (1) or girls' (2)
    /// piece (item-table GenderUsage) goes only to that gender, anything else to everyone. As
    /// in L953, an unknown gender (0, no identity yet) is not checked. An item the catalogue
    /// does not define fits, so the grant itself still refuses it.
    pub fn reward_fits_gender(&self, definition_id: i32, gender: i32) -> bool {
        let need = self.definition_gender(definition_id).unwrap_or(0);
        !matches!(need, 1 | 2) || gender == 0 || need == gender
    }

    /// How the catalogue draws this item (the fields `write_attachment` sends); `None` when the
    /// loaded catalogue does not define it.
    pub fn look(&self, definition_id: i32) -> Option<ItemLook> {
        let definition = self.content.definitions.get(&definition_id)?;
        Some(ItemLook {
            texture: definition.texture.clone(),
            tint_alias: definition.tint_alias.clone(),
            default_tint: definition.default_tint,
        })
    }

    /// T530: the AddNpc attachment row an owned instance puts on a pet actor in `slot`: the
    /// definition's model, texture, tint alias and effect, the instance's dye tint (the
    /// definition's default when the instance is undyed) and the caller's slot. The six fields
    /// `write_attachment` sends, from one place. `None` when the instance is not owned or its
    /// definition is not loaded.
    pub fn attachment(
        &self,
        item_instance_id: i32,
        slot: i32,
    ) -> Option<crate::startup_world::NpcAttachment> {
        let item = self
            .state
            .items
            .iter()
            .find(|item| item.id == item_instance_id && item.count > 0)?;
        let definition = self.sent(item.definition_id)?;
        Some(attachment_row(definition, item.tint, slot))
    }

    /// Every item definition id the loaded catalogue defines, ascending. A
    /// content check can pick a real row without re-parsing the catalogue.
    pub fn definition_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.content.definitions.keys().copied()
    }

    /// Whether this catalogue can grant `quantity` of `definition_id` as one
    /// stack, using the same bound as `grant_with_tint`. A content preflight
    /// uses this to refuse an unpayable reward before entry or a payout. It
    /// checks one row at a time; the whole-bundle preflight goes through
    /// `accepts_reward_bundle`.
    pub fn accepts_reward(&self, definition_id: i32, quantity: u32) -> bool {
        quantity > 0
            && self
                .content
                .definitions
                .get(&definition_id)
                .is_some_and(|definition| definition.fits_one_stack(quantity))
    }

    /// Whether one clone of this bag could grant every `(definition_id,
    /// quantity)` row in order, through `grant_bundle`, the same path a real
    /// payout uses. This is the **bundle** preflight: `accepts_reward` checks
    /// one row's catalogue and stack bounds, but two rows that each pass can
    /// still need a second stack when the bag is full, or overflow `MAX_ITEMS`
    /// together.
    ///
    /// State-only and read-only for the live bag: the clone and its reply
    /// packets are dropped. An empty list fits. A row `grant_bundle` refuses,
    /// or a list longer than `MAX_REWARD_BUNDLE`, is `false`, never a panic.
    pub fn accepts_reward_bundle(&self, items: &[(i32, u32)]) -> bool {
        items.len() <= MAX_REWARD_BUNDLE && self.clone().grant_bundle(0, items).is_ok()
    }

    /// Whether the login 35/37 catalogue already carried this row to the client.
    pub fn definition_was_captured(&self, definition_id: i32) -> bool {
        self.content
            .captured_definition_ids
            .contains(&definition_id)
    }

    /// The serialized `ClientItemDefinition` row, the same bytes a 35/37 batch carries.
    pub fn definition_record(&self, definition_id: i32) -> Option<&[u8]> {
        self.sent(definition_id).map(|definition| definition.bytes.as_slice())
    }

    /// Type 5 cards carry the recipe id in Param1 (`Unknown36`, the word after ResellValue
    /// in `00919e10`). Only a permanent, unapplied unit in the bag can teach a recipe.
    pub(crate) fn held_recipe_id(&self, definition_id: i32) -> Option<u32> {
        if !self.state.items.iter().any(|item| {
            item.definition_id == definition_id
                && item.rental.is_none()
                && item.spendable() > item.consumed_count
        }) {
            return None;
        }
        let bytes = self.definition_record(definition_id)?;
        if le::i32(bytes, past_model_strings(bytes)? + 4)? != 5 {
            return None;
        }
        le::u32(bytes, resell_value_offset(bytes)? + 4)
    }

    /// The definition's coin purchase price, which the merchant stock list displays. `None`
    /// when the record is too short or the stored price is negative.
    pub fn definition_coin_price(&self, definition_id: i32) -> Option<u32> {
        self.definition_purchase_price(definition_id, false)
    }

    /// For purchases priced by the definition rather than stores.json. Match
    /// the client's float32 multiplier and truncation (`piece_083`).
    pub(crate) fn definition_purchase_price(&self, definition_id: i32, member: bool) -> Option<u32> {
        let bytes = self.definition_record(definition_id)?;
        let cost = u32::try_from(le::i32(bytes, DEFINITION_COIN_PRICE.start)?).ok()?;
        if member
            && let Some(at) = member_discount_offset(bytes)
            && let Some(discount @ 1..=100) = le::u32(bytes, at)
        {
            return Some((cost as f32 * (1.0 - discount as f32 * 0.01)) as u32);
        }
        Some(cost)
    }

    /// The same serialized row with its coin purchase price replaced, so a merchant can
    /// advertise the server's `stores.json` quote in a 35/37 definition update. `None` when
    /// the record cannot carry the field.
    pub fn definition_record_with_coin_price(
        &self,
        definition_id: i32,
        price: u32,
    ) -> Option<Vec<u8>> {
        let mut record = self.definition_record(definition_id)?.to_vec();
        let price = i32::try_from(price).ok()?;
        record
            .get_mut(DEFINITION_COIN_PRICE)?
            .copy_from_slice(&price.to_le_bytes());
        Some(record)
    }

    /// What a trade needs from a definition (W163), as `(no_trade, max_stack)`. NO_TRADE is the
    /// byte after the eleven leading words of the serialized row (`piece_096`
    /// `ItemDefinition.no_trade`, inside the 46-byte prefix `Requirement::from_wire` skips) and
    /// a max stack of zero or less means uncapped (R). A row too short to carry the flag has no
    /// entry, so it cannot be offered.
    pub fn trade_flags(&self, definition_id: i32) -> Option<(bool, Option<u32>)> {
        let definition = self.content.definitions.get(&definition_id)?;
        let max_stack = u32::try_from(definition.max_stack)
            .ok()
            .filter(|max| *max > 0);
        Some((*definition.bytes.get(44)? != 0, max_stack))
    }

    /// What the client's Sell tab reads from a definition (T434), as `(no_sale, resell_value)`:
    /// NoSale is byte 45 (object `+0x35`) and ResellValue the dword `resell_value_offset` finds
    /// (`+0xf0`). The tab lists an owned item only when NoSale is clear and ResellValue is
    /// positive (`CanSellItem` `00cf08d0`), and shows ResellValue as its Worth (`00a6e5f0`
    /// case 27). `None` when the row is too short to carry them.
    pub fn sale_flags(&self, definition_id: i32) -> Option<(bool, i32)> {
        let bytes = self.definition_record(definition_id)?;
        let worth = read(bytes, resell_value_offset(bytes)?).ok()?;
        Some((*bytes.get(45)? != 0, worth))
    }

    /// Ordinary reusable equipment only for the rotating Marketplace feature. Offsets in
    /// the block after the model strings follow `inventory_item_table::Row::wire`.
    pub(crate) fn marketplace_equipment(&self, id: i32) -> bool {
        let Some(row) = self.content.definitions.get(&id) else {
            return false;
        };
        let Some(at) = past_model_strings(&row.bytes) else {
            return false;
        };
        (1..=20).contains(&row.slot)
            && !row.requirement.members_only
            && row.max_stack != 0
            && le::i32(&row.bytes, at + 4) == Some(1)
            && le::i32(&row.bytes, at + 34) == Some(0)
            && row.bytes.get(at + 42) == Some(&0)
    }

    pub fn presentation(&self, definition_id: i32) -> io::Result<ItemPresentation> {
        let definition = self
            .content
            .definitions
            .get(&definition_id)
            .ok_or_else(|| invalid("unknown item definition"))?;
        let bytes = &definition.bytes;
        // GenderUsage, then Type, follow the model and texture strings.
        let offset =
            past_model_strings(bytes).ok_or_else(|| invalid("truncated item definition string"))?;
        Ok(ItemPresentation {
            name_id: read(bytes, 4)?,
            description_id: read(bytes, 8)?,
            icon_id: read(bytes, 12)?,
            icon_tint: read(bytes, 16)?,
            item_type: read(bytes, offset + 4)?,
        })
    }

    /// A definition's `(item type, slot, class)` for the pet kit (T485) and the pet clothing
    /// (T530) rules, all read from the serialized `ClientItemDefinition` row the client
    /// receives: type from the block after the model strings and class/slot from the fixed
    /// prefix (class the ninth dword `+32`, slot the eleventh `+40`; `piece_096` `decode_items`
    /// `leading[8]`/`leading[10]`, and the 35/34 reply row sees them at `+44`/`+52` after its
    /// 12-byte header). `None` when the row is unknown or too short to carry them.
    pub fn item_facts(&self, definition_id: i32) -> Option<(i32, i32, i32)> {
        let definition = self.content.definitions.get(&definition_id)?;
        let item_type = self.presentation(definition_id).ok()?.item_type;
        let class = read(&definition.bytes, 32).ok()?;
        let slot = read(&definition.bytes, 40).ok()?;
        Some((item_type, slot, class))
    }

    /// Read-only catalogue fields for staff search. Same layout as `piece_096::decode_items`
    /// and the same profile/slot rules as equip; a short record supplies no invented fields.
    pub(crate) fn admin_item_details(
        &self,
        id: i32,
        job: Option<i32>,
    ) -> Option<osfr_tools::character_admin::ItemDetails> {
        let row = self.content.definitions.get(&id)?;
        if let Some(job) = job
            && !self.content.profiles.get(&job)?.fits(row, row.slot)
        {
            return None;
        }
        let bytes = &row.bytes;
        let at = past_model_strings(bytes)?;
        let item_type = le::i32(bytes, at + 4)?;
        Some(osfr_tools::character_admin::ItemDetails {
            item_type,
            category: le::i32(bytes, at + 8)?,
            rarity: le::i32(bytes, at + 30)?,
            ability: le::i32(bytes, at + 34)?,
            recipe: if item_type == 5 {
                resell_value_offset(bytes).and_then(|pos| le::u32(bytes, pos + 4))
            } else {
                None
            },
            class: row.class_id,
            slot: row.slot,
            level: row.requirement.min_rank.max(slot_min_rank(row.slot)),
            gender: row.requirement.gender,
            members: row.requirement.members_only,
            tint: row.default_tint,
            icon: le::i32(bytes, 12)?,
            icon_tint: le::i32(bytes, 16)?,
            max_stack: row.max_stack,
        })
    }

    pub fn profile_equipment(&self, profile_id: i32) -> Vec<u8> {
        let visible = self.client_visible_state();
        let entries: Vec<_> = visible
            .equipment
            .iter()
            .filter(|e| e.profile_id == profile_id)
            .collect();
        let mut bytes = (entries.len() as i32).to_le_bytes().to_vec();
        for entry in entries {
            bytes.extend(entry.slot.to_le_bytes());
            bytes.extend(entry.item_id.to_le_bytes());
            bytes.extend(entry.category.to_le_bytes());
        }
        bytes
    }

    pub fn definitions_packet(&self) -> Vec<u8> {
        let visible_owned_ids: Vec<_> = self
            .state
            .items
            .iter()
            .filter(|item| self.content.definitions.contains_key(&item.definition_id))
            .map(|item| item.definition_id)
            .collect();
        // (R) Send captured rows plus owned additions, not the full 58k map.
        let mut ids = self.content.captured_definition_ids.clone();
        ids.extend(visible_owned_ids.iter().copied());
        let definitions: Vec<_> = ids
            .iter()
            .filter_map(|id| self.sent(*id))
            .map(|definition| definition.bytes.clone())
            .collect();
        // `client_visible_state` applies the fail-closed (R) policy to the
        // corresponding self/equipment packets; this verifies their coverage.
        v2_fixes::encode_definition_batch_v2(&definitions, &visible_owned_ids)
            .expect("visible owned definitions are present in the startup catalogue")
    }

    /// `profile`'s slot-7 weapon definition when its live `ClientItemDefinition`
    /// row names `required_class` and the weapon slot (native `008e3760` class
    /// at row 44, slot at row 52). `None` when the slot is empty, the item is
    /// not owned, or the class differs. One join for the cast gate in
    /// `abilities::equipped_weapon_matches` and the toolbar label in
    /// `OpeningAbilities::weapon_label`.
    pub fn equipped_weapon_for_class(&self, profile: i32, required_class: i32) -> Option<i32> {
        if required_class <= 0 {
            return None;
        }
        let item_id = self.weapon_in_hand(&self.state, profile);
        let item = self
            .state
            .items
            .iter()
            .find(|item| item.id == item_id && item.count > 0)?;
        let request = [
            vec![35, 0, 34, 0],
            item.definition_id.to_le_bytes().to_vec(),
            vec![0; 4],
        ]
        .concat();
        let replies = self.definition_replies(&request).ok()?;
        let row = replies.first()?;
        let class = i32::from_le_bytes(row.get(44..48)?.try_into().ok()?);
        (self.same_weapon_family(class, required_class)
            && row.get(52..56) == Some(7_i32.to_le_bytes().as_slice()))
        .then_some(item.definition_id)
    }

    /// L1243: the client joins a job's weapon classes by wield type (`ItemClasses.txt`): Brawler's
    /// 1- and 2-handed hammers (71, 5) are wield 13, Medic's scalpels, bonesaws and reflex hammers
    /// (27, 28, 20) wield 14, Ninja's swords and kamas (6, 30) wield 9. A job that names one of
    /// its classes takes them all; 1,425 such weapons had left their job unarmed.
    fn same_weapon_family(&self, class: i32, required: i32) -> bool {
        same_family(&self.content.weapon_wield, class, required)
    }

    /// `profile`'s weapon (slot 7) definition's client wield type, 0 when the slot is empty or
    /// the item or definition is missing. Same join as `abilities::equipped_weapon_matches`;
    /// never reads `EquippedItem.category` as a class. Negative content values clamp to 0.
    pub fn equipped_wield_type(&self, profile: i32) -> i32 {
        let item_id = self.weapon_in_hand(&self.state, profile);
        self.state
            .items
            .iter()
            .find(|i| i.id == item_id && i.count > 0)
            .and_then(|item| self.content.definitions.get(&item.definition_id))
            .map_or(0, |definition| definition.wield_type.max(0))
    }

    /// L1249 (A61): the weapon definition whose row names ability `ability_id`, and the toolbar
    /// slot that entry stands for (its first word: 0 basic, 1 super). `profile`'s equipped weapon
    /// is tried first, then every captured row: the client asks while it only shows an item (an
    /// Equipment tab tile, a tooltip), before any equip, and never asks again.
    pub fn weapon_ability(&self, profile: i32, ability_id: i32) -> Option<(i32, i32)> {
        let named = |definition: i32| {
            let mut entries = ability_entries(self.definition_record(definition)?)?;
            entries.find_map(|[slot, ability, _, _]| (ability == ability_id).then_some((definition, slot)))
        };
        let item_id = self.weapon_in_hand(&self.state, profile);
        let equipped = (self.state.items.iter()).find(|i| i.id == item_id && i.count > 0);
        // L1250: a release-table weapon's ids name their own row.
        let built = ability_id.checked_sub(ITEM_ABILITY_BASE).filter(|n| *n >= 0).map(|n| n / 2);
        equipped
            .and_then(|item| named(item.definition_id))
            .or_else(|| built.and_then(named))
            .or_else(|| self.content.captured_definition_ids.iter().find_map(|&id| named(id)))
    }

    /// PassiveAbilityId is the seventh effect word after the two model strings.
    /// Read the actual equipped instance (capture overrides included), never an
    /// offered item, an inactive outfit, or a count of identical items in the bag.
    pub(crate) fn equipped_passives(&self, profile: i32, level: u32) -> impl Iterator<Item = (i32, i32)> + '_ {
        let job = self.content.profiles.get(&profile);
        let weapon = self.weapon_in_hand(&self.state, profile);
        self.state.equipment.iter().filter_map(move |worn| {
            if worn.profile_id != profile || worn.item_id == 0 {
                return None;
            }
            let id = if worn.slot == WEAPON_SLOT { weapon } else { worn.item_id };
            let item = self.state.items.iter().find(|i| i.id == id && i.spendable() > 0)?;
            let row = self.content.definitions.get(&item.definition_id)?;
            if row.slot != worn.slot || !job?.allows(row) || row.requirement.min_rank > level as i32 {
                return None;
            }
            let id = read(&row.bytes, past_model_strings(&row.bytes)? + 38).ok()?;
            (id > 0).then_some((row.slot, id))
        })
    }

    /// Combat and preview must use the same definition, including its original text keys.
    pub(crate) fn weapon_identity(&self, item_id: i32) -> crate::encounter::kits::WeaponFacts {
        weapon_identity(item_id, self.definition_record(item_id).unwrap_or_default())
    }

    pub(crate) fn weapon_facts(&self, item_id: i32) -> crate::encounter::kits::WeaponFacts {
        let record = self.definition_record(item_id).unwrap_or_default();
        let mut facts = weapon_identity(item_id, record);
        // Prefer the weapon's own basic entry, including captured per-item overrides.
        facts.icon_id = ability_entries(record)
            .and_then(|mut rows| rows.find(|row| row[0] == 0 && row[3] > 0))
            .map(|row| row[3])
            .or_else(|| weapon_image(read(record, 12).ok()?))
            .unwrap_or(0);
        facts
    }

    /// `profile`'s slot-7 weapon's own ability entries `(slot, ability id)`; empty when no weapon
    /// is equipped or its row names none.
    pub fn equipped_weapon_abilities(&self, profile: i32) -> Vec<(i32, i32)> {
        let item_id = self.weapon_in_hand(&self.state, profile);
        (self.state.items.iter())
            .find(|i| i.id == item_id && i.count > 0)
            .and_then(|item| ability_entries(self.definition_record(item.definition_id)?))
            .map_or_else(Vec::new, |entries| entries.map(|[slot, ability, _, _]| (slot, ability)).collect())
    }

    /// Whether `definition` is a slot-7 weapon of `required_class`'s wield family (L1243).
    pub fn weapon_of_family(&self, definition: i32, required_class: i32) -> bool {
        let Some(row) = self.definition_record(definition) else {
            return false;
        };
        let (Ok(class), Ok(slot)) = (read(row, 32), read(row, 40)) else {
            return false;
        };
        slot == 7 && required_class > 0 && self.same_weapon_family(class, required_class)
    }

    /// Native CharacterAttachmentData list for a complete class outfit.
    pub fn profile_attachments(&self, profile_id: i32) -> io::Result<Vec<u8>> {
        let visible = self.client_visible_state();
        let mut attachments = Vec::new();
        let mut count = 0i32;
        for entry in visible
            .equipment
            .iter()
            .filter(|e| e.profile_id == profile_id && e.item_id != 0)
        {
            let item = visible
                .items
                .iter()
                .find(|i| i.id == entry.item_id)
                .ok_or_else(|| invalid("equipment item is missing"))?;
            let definition = self
                .sent(item.definition_id)
                .ok_or_else(|| invalid("equipment definition is missing"))?;
            write_attachment(&mut attachments, definition, item.tint, entry.slot);
            count += 1;
        }
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.extend(attachments);
        Ok(bytes)
    }

    /// L052: an outfit worn without owned items (a staff job's default items), each piece in
    /// its definition's slot and default tint. None when a definition is unknown or the outfit
    /// lacks a slot `ProcessProfileSwap` requires, so the client never gets a group it rejects.
    pub fn outfit_attachments(&self, definitions: &[i32]) -> Option<Vec<u8>> {
        let mut rows = Vec::new();
        let mut slots = BTreeSet::new();
        for id in definitions {
            let definition = self.sent(*id)?;
            write_attachment(&mut rows, definition, 0, definition.slot);
            slots.insert(definition.slot);
        }
        if !BTreeSet::from(REQUIRED_PROFILE_SLOTS).is_subset(&slots) {
            return None;
        }
        // Staff data holds at most 16 pieces (`StaffJobFile::is_valid`).
        let mut bytes = (definitions.len() as i32).to_le_bytes().to_vec();
        bytes.extend(rows);
        Some(bytes)
    }

    /// Whether this profile has every slot `ProcessProfileSwap` requires.
    /// Uses the same visible equipment rows that `profile_attachments` sends.
    pub fn has_required_profile_slots(&self, profile_id: i32) -> bool {
        let visible = self.client_visible_state();
        REQUIRED_PROFILE_SLOTS.into_iter().all(|slot| {
            visible.equipment.iter().any(|entry| {
                entry.profile_id == profile_id && entry.slot == slot && entry.item_id != 0
            })
        })
    }

    pub fn equip_owned_definition(
        &mut self,
        definition_id: i32,
        profile_id: i32,
    ) -> io::Result<InventoryOutcome> {
        let definition = self
            .content
            .definitions
            .get(&definition_id)
            .ok_or_else(|| invalid("unknown starter definition"))?;
        let slot = definition.slot;
        let item = self
            .state
            .items
            .iter()
            .find(|i| i.definition_id == definition_id)
            .ok_or_else(|| invalid("starter item is not owned"))?;
        self.equip(item.id, profile_id, slot, None)
    }

    pub fn validate_state(state: &InventoryState) -> io::Result<()> {
        if state.coins > i32::MAX as u32
            || state.items.len() > MAX_ITEMS
            || state.equipment.len() > 1024
        {
            return Err(invalid("inventory state exceeds bounds"));
        }
        let mut ids = BTreeSet::new();
        for item in &state.items {
            if item.id <= 0
                || item.definition_id <= 0
                || item.tint < 0
                || item.count == 0
                || item.count > i32::MAX as u32
                || item.consumed_count > item.count
                || item.stored_count > i32::MAX as u32
                // P-banking: banked and consumed units are both parts of the count.
                || item.stored_count.saturating_add(item.consumed_count) > item.count
                || item.ability_count < 0
                || !ids.insert(item.id)
                || item
                    .rental
                    .as_ref()
                    .is_some_and(|r| r.expiration < 0 || r.upsells < 0 || r.bundle_id < 0)
            {
                return Err(invalid("invalid inventory item"));
            }
        }
        let mut slots = BTreeSet::new();
        if state.next_instance_id.is_some_and(|next| {
            next <= i64::from(ids.last().copied().unwrap_or(0))
                || next > i64::from(i32::MAX) + 1
                || next < 1
        }) {
            return Err(invalid("invalid inventory instance counter"));
        }
        for equipment in &state.equipment {
            if equipment.profile_id <= 0
                || equipment.slot < 0
                || equipment.category < 0
                || equipment.item_id < 0
                || (equipment.item_id != 0 && !ids.contains(&equipment.item_id))
                || !slots.insert((equipment.profile_id, equipment.slot))
            {
                return Err(invalid("invalid inventory equipment"));
            }
        }
        Ok(())
    }

    fn validate_content_state(&self) -> io::Result<()> {
        Self::validate_state(&self.state)?;
        // A loaded manifest always proves at least its coins and items spans; no spans means
        // `without_content`, whose empty catalogue has nothing to compare the save against.
        if self.content.spans.is_empty() {
            return Ok(());
        }
        // Every captured row must survive; a row beyond them is checked against the job below.
        let captured = self.content.initial_state.as_ref();
        let expected: BTreeSet<_> = captured
            .unwrap_or(&self.content.default_state)
            .equipment
            .iter()
            .map(|e| (e.profile_id, e.slot))
            .collect();
        let actual: BTreeSet<_> = self
            .state
            .equipment
            .iter()
            .map(|e| (e.profile_id, e.slot))
            .collect();
        if !expected.is_subset(&actual) {
            return Err(invalid(
                "saved equipment layout differs from supported profiles",
            ));
        }
        for item in &self.state.items {
            // An item of a mod that is off, or of a newer release that another device of the player
            // has, waits in the save: refusing it would keep the player out of the world.
            if item.definition_id <= 0
                && !self.content.definitions.contains_key(&item.definition_id)
                && !self.of_the_start(item)
            {
                return Err(invalid("saved inventory has an unknown definition"));
            }
        }
        for equipment in &self.state.equipment {
            // The clothes of a job that is unknown here wait in the save with the job (`profiles`).
            let Some(profile) = self.content.profiles.get(&equipment.profile_id) else {
                continue;
            };
            let initial = (self.content.supported_equipment.iter()).find(|entry| {
                entry.profile_id == equipment.profile_id && entry.slot == equipment.slot
            });
            // A shared slot (costume, runes, accessories) has a row only once something is worn.
            if initial.is_none() && !SHARED_SLOTS.contains(&equipment.slot) {
                return Err(invalid("unknown saved equipment slot"));
            }
            if !profile.has_slot(equipment.slot)
                || (equipment.category != equipment.slot
                    && initial.is_none_or(|initial| equipment.category != initial.category))
            {
                return Err(invalid("invalid saved equipment layout"));
            }
            // (R) The worn item may be unknown here, or another version may have changed where it goes.
            // The saved link stays; `client_visible_state` does not show it.
        }
        Ok(())
    }

    /// Startup packet view. Reconstructed policy (R): retain unavailable rows
    /// in persisted state while omitting their instances and equipment links.
    pub fn client_visible_state(&self) -> InventoryState {
        let mut visible = self.state.clone();
        visible
            .items
            .retain(|item| self.content.definitions.contains_key(&item.definition_id));
        if !self.content.profiles.is_empty() {
            visible.equipment.retain(|worn| self.content.profiles.contains_key(&worn.profile_id));
        }
        let owned: BTreeMap<_, _> = self.state.items.iter().map(|item| (item.id, item)).collect();
        for equipment in &mut visible.equipment {
            let worn = owned.get(&equipment.item_id).copied();
            let defined = worn.and_then(|item| self.content.definitions.get(&item.definition_id));
            let shown = defined.is_some_and(|definition| {
                let profile = self.content.profiles.get(&equipment.profile_id);
                !self.lacks_model(definition.id)
                    && profile.is_some_and(|profile| profile.fits(definition, equipment.slot))
            });
            let waits = worn.is_some_and(|item| defined.is_some() || !self.of_the_start(item));
            if equipment.item_id != 0 && !shown {
                let (profile, slot) = (equipment.profile_id, equipment.slot);
                let instead = match slot {
                    WEAPON_SLOT if waits => self.instead(&self.state, profile, slot),
                    _ if waits && REQUIRED_PROFILE_SLOTS.contains(&slot) => (self.instead(&self.state, profile, slot))
                        .or_else(|| self.lent(profile, slot, &mut visible.items)),
                    _ => None,
                };
                equipment.item_id = instead.unwrap_or(0);
            }
        }
        visible
    }

    /// An item every new player is given; some of them have no row in the captured data.
    fn of_the_start(&self, item: &InventoryItem) -> bool {
        let same = |start: &InventoryItem| {
            (start.id, start.definition_id, start.tint) == (item.id, item.definition_id, item.tint)
        };
        self.content.default_state.items.iter().any(same)
    }

    /// Clothes that are unknown here, or that this version made for another place, are not shown, and
    /// the client shows no world to a player without a shirt or trousers. So this owned piece is shown
    /// there, the plainest one; so is a weapon in the hand. The save keeps what was worn, and the mod or
    /// the release that knows it brings it back.
    fn instead(&self, state: &InventoryState, profile_id: i32, slot: i32) -> Option<i32> {
        let profile = self.content.profiles.get(&profile_id)?;
        let fitting = state.items.iter().filter(|item| item.spendable() > 0).filter_map(|item| {
            let definition = self.content.definitions.get(&item.definition_id)?;
            let needs = &definition.requirement;
            profile
                .fits(definition, slot)
                .then_some(((needs.gender != 0, needs.members_only, needs.min_rank), item.id))
        });
        fitting.min().map(|(_, id)| id)
    }

    /// For whoever owns nothing else to wear there: the plainest piece among the captured rows, in
    /// this view only (R). It is not in the save, so every request about it is refused.
    fn lent(&self, profile_id: i32, slot: i32, shown: &mut Vec<InventoryItem>) -> Option<i32> {
        let profile = self.content.profiles.get(&profile_id)?;
        let rows = self.content.captured_definition_ids.iter().filter_map(|id| self.content.definitions.get(id));
        let plainest = rows.filter(|row| profile.fits(row, slot)).min_by_key(|row| {
            let needs = &row.requirement;
            (needs.gender != 0, needs.members_only, needs.min_rank, row.id)
        })?;
        let same = |item: &&InventoryItem| item.definition_id == plainest.id;
        if let Some(item) = shown.iter().find(same) {
            return Some(item.id);
        }
        // From the top of the numbers, which a bag never reaches.
        let id = (0..=i32::MAX).rev().find(|id| shown.iter().all(|item| item.id != *id))?;
        shown.push(InventoryItem {
            definition_id: plainest.id,
            tint: 0,
            id,
            count: 1,
            consumed_count: 0,
            stored_count: 0,
            last_cast_time: i64::from(i32::MAX),
            rental: None,
            ability_count: 0,
            activate_enabled: false,
        });
        Some(id)
    }

    /// Whether `grant_coins(amount)` would succeed on the live balance: the
    /// stored total is a `u32` but the wire coin field is `i32`.
    pub fn can_grant_coins(&self, amount: u32) -> bool {
        self.coins_after_grant(amount).is_some()
    }

    /// The balance `grant_coins(amount)` leaves, stored and on the wire; `None` past `i32::MAX`.
    fn coins_after_grant(&self, amount: u32) -> Option<(u32, i32)> {
        let coins = self.state.coins.checked_add(amount)?;
        Some((coins, i32::try_from(coins).ok()?))
    }

    pub fn grant_coins(&mut self, amount: u32) -> io::Result<InventoryOutcome> {
        let Some((coins, wire)) = self.coins_after_grant(amount) else {
            return Err(invalid("coin balance overflow"));
        };
        if amount == 0 {
            return Ok(InventoryOutcome::default());
        }
        self.state.coins = coins;
        let mut reply = header(38, 19);
        put(&mut reply, wire);
        Ok(InventoryOutcome {
            replies: vec![reply],
            changed: true,
            ..InventoryOutcome::default()
        })
    }

    /// Coins just granted were a payout for playing (Cash Cow, Loaded, Filthy Rich).
    pub(crate) fn note_earned_coins(&mut self, amount: u32) {
        self.earned = self.earned.saturating_add(amount);
    }

    pub(crate) fn take_earned_coins(&mut self) -> u32 {
        std::mem::take(&mut self.earned)
    }

    /// Take `amount` coins for a server-priced service; a wallet below it is an
    /// error and changes nothing. Answers with the 38/19 balance.
    pub fn spend_coins(&mut self, amount: u32) -> io::Result<InventoryOutcome> {
        let coins = self
            .state
            .coins
            .checked_sub(amount)
            .ok_or_else(|| invalid("not enough coins"))?;
        if amount == 0 {
            return Ok(InventoryOutcome::default());
        }
        // A validated bag holds at most `i32::MAX`; only an unvalidated save
        // (`without_content`) can be above it, and that is refused, not wrapped.
        let wire =
            i32::try_from(coins).map_err(|_| invalid("coin balance exceeds its i32 field"))?;
        self.state.coins = coins;
        let mut reply = header(38, 19);
        put(&mut reply, wire);
        Ok(InventoryOutcome {
            replies: vec![reply],
            changed: true,
            ..InventoryOutcome::default()
        })
    }

    /// Replace the whole state with `after`, a settled trade's validated state (W163, lead),
    /// and return the client updates that turn the current view into it: removed stacks
    /// (38/4), new stacks with their definitions (38/2), changed counts (item update) and the
    /// coin balance (38/19). Nothing changes if `after` does not validate.
    pub fn adopt_state(&mut self, after: InventoryState) -> io::Result<Vec<Vec<u8>>> {
        let mut staged = self.clone();
        staged.state = after;
        staged.validate_content_state()?;
        let mut replies = Vec::new();
        for old in &self.state.items {
            if !staged.state.items.iter().any(|item| item.id == old.id) {
                let mut reply = header(38, 4);
                put(&mut reply, old.id);
                replies.push(reply);
            }
        }
        for item in &staged.state.items {
            match self.state.items.iter().find(|old| old.id == item.id) {
                Some(old) if old == item => {}
                Some(_) => replies.push(item_update(item)),
                None => {
                    let definition = staged
                        .sent(item.definition_id)
                        .ok_or_else(|| invalid("unknown traded definition"))?;
                    if !staged
                        .content
                        .captured_definition_ids
                        .contains(&item.definition_id)
                    {
                        replies.push(
                            v2_fixes::encode_definition_batch_v2(
                                &[definition.bytes.clone()],
                                &[item.definition_id],
                            )
                            .map_err(invalid)?,
                        );
                    }
                    let mut payload = Vec::new();
                    write_item(&mut payload, item)?;
                    payload.extend_from_slice(&definition.bytes);
                    let mut reply = header(38, 2);
                    put(&mut reply, payload.len() as i32);
                    reply.extend(payload);
                    replies.push(reply);
                }
            }
        }
        if staged.state.coins != self.state.coins {
            let mut reply = header(38, 19);
            put(&mut reply, staged.state.coins as i32);
            replies.push(reply);
        }
        *self = staged;
        Ok(replies)
    }

    pub fn grant(
        &mut self,
        coins: u32,
        definition_id: i32,
        quantity: u32,
    ) -> io::Result<InventoryOutcome> {
        self.grant_with_tint(coins, definition_id, quantity, 0)
    }

    pub fn grant_with_tint(
        &mut self,
        coins: u32,
        definition_id: i32,
        quantity: u32,
        tint: i32,
    ) -> io::Result<InventoryOutcome> {
        self.grant_with_record(coins, definition_id, quantity, tint, None, None)
    }

    // A merchant can override the displayed prices, never the item rules or saved data.
    pub(crate) fn grant_with_record(
        &mut self,
        coins: u32,
        definition_id: i32,
        quantity: u32,
        tint: i32,
        record: Option<Vec<u8>>,
        buy_back_instance: Option<i32>,
    ) -> io::Result<InventoryOutcome> {
        let mut staged = self.clone();
        let mut outcome = staged.grant_coins(coins)?;
        staged.add_to_bundle(definition_id, quantity, tint, record, buy_back_instance, &mut outcome)?;
        staged.validate_content_state()?;
        *self = staged;
        Ok(outcome)
    }

    /// Mutates only a staged bag; callers discard it on any error.
    fn add_to_bundle(
        &mut self,
        definition_id: i32,
        quantity: u32,
        tint: i32,
        record: Option<Vec<u8>>,
        buy_back_instance: Option<i32>,
        outcome: &mut InventoryOutcome,
    ) -> io::Result<()> {
        if tint < 0 {
            return Err(invalid("invalid item tint"));
        }
        if quantity == 0 || quantity > i32::MAX as u32 {
            return Err(invalid("invalid reward quantity"));
        }
        let definition = self
            .content
            .definitions
            .get(&definition_id)
            .ok_or_else(|| invalid("unknown reward definition"))?;
        if !definition.fits_one_stack(quantity) {
            return Err(invalid("reward exceeds maximum stack"));
        }
        let bytes = &record.clone().unwrap_or_else(|| self.sent(definition_id).unwrap_or(definition).bytes.clone());
        if record.is_some() || !self.content.captured_definition_ids.contains(&definition_id) {
            // The same definition must precede a stack update and accompany a new item.
            outcome.replies.push(
                v2_fixes::encode_definition_batch_v2(std::slice::from_ref(bytes), &[definition_id])
                    .map_err(invalid)?,
            );
        }
        let can_stack = |item: &InventoryItem| {
            item.definition_id == definition_id
                && item.tint == tint
                && item.rental.is_none()
                && item
                    .count
                    .checked_add(quantity)
                    .is_some_and(|count| definition.fits_one_stack(count))
        };
        let stack = if let Some(id) = buy_back_instance {
            // Return to the surviving stack, not an earlier copy of the same color. A
            // removed stack gets a fresh ID below, so an old sell packet cannot spend it.
            let held = self.state.items.iter_mut().find(|item| item.id == id);
            if held.as_deref().is_some_and(|item| !can_stack(item))
                || self.state.equipment.iter().any(|entry| entry.item_id == id)
            {
                return Err(invalid("buy-back stack is no longer available"));
            }
            held
        } else {
            self.state.items.iter_mut().find(|item| can_stack(item))
        };
        if let Some(item) = stack {
            item.count += quantity;
            outcome.granted.push((item.id, quantity));
            outcome.replies.push(item_update(item));
        } else {
            if self.state.items.len() >= MAX_ITEMS {
                return Err(invalid("inventory is full"));
            }
            let live_ids: Vec<_> = self.state.items.iter().map(|item| item.id).collect();
            let (id, next) =
                instance_ids::allocate_from_snapshot(self.state.next_instance_id, &live_ids)
                    .map_err(|error| invalid(format!("item ID allocation: {error:?}")))?;
            self.state.next_instance_id = Some(next);
            let item = InventoryItem {
                definition_id,
                tint,
                id,
                count: quantity,
                consumed_count: 0,
                stored_count: 0,
                last_cast_time: i64::from(i32::MAX),
                rental: None,
                ability_count: 0,
                activate_enabled: false,
            };
            outcome.granted.push((id, quantity));
            let mut payload = Vec::new();
            write_item(&mut payload, &item)?;
            payload.extend_from_slice(bytes);
            let mut reply = header(38, 2);
            put(&mut reply, payload.len() as i32);
            reply.extend(payload);
            outcome.replies.push(reply);
            self.state.items.push(item);
        }
        outcome.changed = true;
        Ok(())
    }

    /// Commit an entire reward bundle, including its allocation metadata, or nothing.
    pub fn grant_bundle(
        &mut self,
        coins: u32,
        items: &[(i32, u32)],
    ) -> io::Result<InventoryOutcome> {
        let (next, outcome) = self.staged_bundle(coins, items.iter().copied())?;
        *self = next;
        Ok(outcome)
    }

    pub(crate) fn staged_bundle(
        &self,
        coins: u32,
        items: impl Iterator<Item = (i32, u32)>,
    ) -> io::Result<(Self, InventoryOutcome)> {
        let mut staged = self.clone();
        let mut outcome = staged.grant_coins(coins)?;
        for (definition, quantity) in items {
            staged.add_to_bundle(definition, quantity, 0, None, None, &mut outcome)?;
        }
        if !outcome.granted.is_empty() {
            staged.validate_content_state()?;
        }
        Ok((staged, outcome))
    }

    /// Server-authorized consumption; no unverified client delete opcode is invented.
    pub fn consume(&mut self, item_id: i32, quantity: u32) -> io::Result<InventoryOutcome> {
        let mut staged = self.clone();
        let index = staged
            .state
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or_else(|| invalid("unknown item"))?;
        // P-banking: banked units are not in the bag, so nothing spends them.
        if quantity == 0 || quantity > staged.state.items[index].spendable() {
            return Err(invalid("invalid consumed quantity"));
        }
        let mut outcome = InventoryOutcome {
            replies: Vec::new(),
            changed: true,
            granted: Vec::new(),
        };
        if staged.state.items[index].count == quantity {
            for equipped in staged
                .state
                .equipment
                .iter_mut()
                .filter(|entry| entry.item_id == item_id)
            {
                equipped.item_id = 0;
                let mut reply = header(38, 6);
                put(&mut reply, equipped.slot);
                put(&mut reply, equipped.profile_id);
                outcome.replies.push(reply);
            }
            staged.state.items.remove(index);
            let mut reply = header(38, 4);
            put(&mut reply, item_id);
            outcome.replies.push(reply);
        } else {
            let item = &mut staged.state.items[index];
            item.count -= quantity;
            item.consumed_count = item.consumed_count.min(item.count);
            outcome.replies.push(item_update(item));
        }
        staged.validate_content_state()?;
        *self = staged;
        Ok(outcome)
    }

    /// Server-authorized consumption of `quantity` units of one definition across its
    /// non-rental stacks (a rental can be used but never spent), or nothing: a bag that holds
    /// fewer units changes not at all. Each emptied stack keeps `consume`'s own replies.
    pub fn consume_definition(
        &mut self,
        definition_id: i32,
        quantity: u32,
    ) -> io::Result<InventoryOutcome> {
        let mut staged = self.clone();
        let stacks: Vec<_> = staged
            .state
            .items
            .iter()
            .filter(|item| item.definition_id == definition_id && item.rental.is_none())
            .map(|item| (item.id, item.spendable()))
            .filter(|&(_, available)| available > 0)
            .collect();
        let mut outcome = InventoryOutcome {
            replies: Vec::new(),
            changed: false,
            granted: Vec::new(),
        };
        let mut remaining = quantity;
        for (id, available) in stacks {
            if remaining == 0 {
                break;
            }
            let take = available.min(remaining);
            let consumed = staged.consume(id, take)?;
            outcome.changed |= consumed.changed;
            outcome.replies.extend(consumed.replies);
            remaining -= take;
        }
        if remaining != 0 {
            return Err(invalid("the bag holds fewer units than were consumed"));
        }
        *self = staged;
        Ok(outcome)
    }

    /// Pure lookup/encoding: no I/O or mutation. W87's 00a3da40 writer and
    /// 008d7980 reader carry family, subtype, ID, blob length and blob.
    /// (R) Cap at one ID, require an empty request blob and ignore unknown IDs. The client also
    /// asks for ID 0, an empty slot: no item, so no answer and no refusal.
    /// Replies are bounded by the validated 65,536-byte row limit plus header.
    pub fn definition_replies(&self, inner: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        if inner.len() != 12 || !inner.starts_with(&[35, 0, 34, 0]) || read(inner, 8)? != 0 {
            return Err(invalid("invalid item definition request"));
        }
        let id = read(inner, 4)?;
        if id < 0 {
            return Err(invalid("invalid item definition ID"));
        }
        let Some(definition) = self.sent(id) else {
            return Ok(Vec::new());
        };
        let mut reply = header(35, 34);
        put(&mut reply, id);
        put(&mut reply, definition.bytes.len() as i32);
        reply.extend_from_slice(&definition.bytes);
        Ok(vec![reply])
    }

    /// Equip routing without player facts: ownership, slot and class only.
    /// Callers that know the player should use `handle_with`.
    pub fn handle(&mut self, inner: &[u8]) -> io::Result<InventoryOutcome> {
        self.route(inner, None)
    }

    /// As `handle`, and also refuses equips and unequips the player may not
    /// make (profile not unlocked, members only, gender, rank, expired rental).
    /// A refusal leaves state unchanged and replies with a chat line (R: no
    /// native refusal packet is recovered; the client greys such items out).
    pub fn handle_with(
        &mut self,
        inner: &[u8],
        player: &EquipContext,
    ) -> io::Result<InventoryOutcome> {
        self.route(inner, Some(player))
    }

    fn route(
        &mut self,
        inner: &[u8],
        player: Option<&EquipContext>,
    ) -> io::Result<InventoryOutcome> {
        let (Some(family), Some(opcode)) = (le::u16(inner, 0), le::u16(inner, 2)) else {
            return Err(invalid("invalid inventory message length"));
        };
        if inner.len() > 4096 {
            return Err(invalid("invalid inventory message length"));
        }
        if family == 35 && opcode == 34 {
            return Ok(InventoryOutcome {
                replies: self.definition_replies(inner)?,
                changed: false,
                ..InventoryOutcome::default()
            });
        }
        if family != 42 {
            return Err(invalid("not an inventory request"));
        }
        match opcode {
            2 => {
                if inner.len() != 12 {
                    return Err(invalid("invalid unequip request"));
                }
                let (slot, profile) = (read(inner, 4)?, read(inner, 8)?);
                if player.is_some_and(|p| !p.profile_ranks.contains_key(&profile)) {
                    return Ok(refused("That class is not unlocked."));
                }
                // The client hides the body under Chest and Legs and draws nothing in its place:
                // taking either off leaves holes (native 2026-12-23), so they are only swapped.
                if player.is_some() && REQUIRED_PROFILE_SLOTS.contains(&slot) {
                    return Ok(refused(
                        "You can't take that off. Put on something else instead.",
                    ));
                }
                let entry = self
                    .state
                    .equipment
                    .iter_mut()
                    .find(|entry| entry.profile_id == profile && entry.slot == slot)
                    .ok_or_else(|| invalid("unknown equipment slot"))?;
                let changed = entry.item_id != 0;
                entry.item_id = 0;
                let mut reply = header(38, 6);
                put(&mut reply, slot);
                put(&mut reply, profile);
                Ok(InventoryOutcome {
                    replies: vec![reply],
                    changed,
                    ..InventoryOutcome::default()
                })
            }
            3 => {
                if inner.len() != 16 {
                    return Err(invalid("invalid equip request"));
                }
                self.equip(read(inner, 4)?, read(inner, 8)?, read(inner, 12)?, player)
            }
            8 => {
                if inner.len() != 20 {
                    return Err(invalid("invalid item-record equip request"));
                }
                let (definition, tint) = (read(inner, 4)?, read(inner, 8)?);
                let id = self
                    .state
                    .items
                    .iter()
                    .find(|item| item.definition_id == definition && item.tint == tint)
                    .ok_or_else(|| invalid("unowned item record"))?
                    .id;
                self.equip(id, read(inner, 12)?, read(inner, 16)?, player)
            }
            // Style-card/customization, toolbar and other actions remain outside
            // this layer. They must not silently consume or delete an item.
            _ => Ok(InventoryOutcome::default()),
        }
    }

    /// For an equip request (42/3 or 42/8) that asks for an owned item in its own slot: that slot,
    /// and every job that may wear the item there.
    pub(crate) fn wearers(&self, request: &[u8]) -> Option<(i32, Vec<i32>)> {
        let field = |at| read(request, at).ok();
        let owned = |item: &&InventoryItem| match request.get(..4) {
            Some([42, 0, 3, 0]) => field(4) == Some(item.id),
            Some([42, 0, 8, 0]) => field(4) == Some(item.definition_id) && field(8) == Some(item.tint),
            _ => false,
        };
        let item = self.state.items.iter().find(owned)?;
        let definition = self.content.definitions.get(&item.definition_id)?;
        let slot = field(request.len().checked_sub(4)?).filter(|slot| *slot == definition.slot)?;
        let fitting = self.content.profiles.values().filter(|profile| profile.fits(definition, slot));
        Some((slot, fitting.map(|profile| profile.id).collect()))
    }

    pub(crate) fn equip(
        &mut self,
        id: i32,
        profile_id: i32,
        slot: i32,
        player: Option<&EquipContext>,
    ) -> io::Result<InventoryOutcome> {
        let item = self
            .state
            .items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| invalid("unowned inventory item"))?;
        let definition = self
            .content
            .definitions
            .get(&item.definition_id)
            .ok_or_else(|| invalid("unknown equipment definition"))?;
        let profile = self
            .content
            .profiles
            .get(&profile_id)
            .ok_or_else(|| invalid("unknown profile"))?;
        if !profile.fits(definition, slot) {
            return Err(invalid("equipment does not match profile or slot"));
        }
        if let Some(reason) = player.and_then(|p| ineligible(p, item, definition, profile_id, slot))
        {
            return Ok(refused(&reason));
        }
        if self.lacks_model(definition.id) {
            return Ok(refused(missing_models::MESSAGE));
        }
        let sent = self.sent(item.definition_id).unwrap_or(definition);
        let replies = worn_packets(self.content.player_guid, item, sent, profile_id);
        // A save made from the captured rows has none for a later slot; `profile.slots` allows it.
        let has_row = |entry: &EquippedItem| entry.profile_id == profile_id && entry.slot == slot;
        if !self.state.equipment.iter().any(has_row) {
            self.state.equipment.push(EquippedItem {
                profile_id,
                slot,
                item_id: 0,
                category: slot,
            });
        }
        let entry = self
            .state
            .equipment
            .iter_mut()
            .find(|entry| has_row(entry))
            .ok_or_else(|| invalid("unknown equipment slot"))?;
        let changed = entry.item_id != id;
        entry.item_id = id;
        entry.category = slot;
        Ok(InventoryOutcome {
            replies,
            changed,
            ..InventoryOutcome::default()
        })
    }

    /// GenderFilter immediately follows the verified item list in ClientPcData.
    /// Apply before any variable-length inventory or appearance splice.
    pub fn patch_gender(&self, template: &[u8], gender: i32) -> io::Result<Vec<u8>> {
        if !matches!(gender, 1 | 2) {
            return Err(invalid("invalid character gender"));
        }
        let span = self
            .content
            .spans
            .iter()
            .find(|s| s.kind == "items")
            .ok_or_else(|| invalid("missing items proof"))?;
        let end = span
            .offset
            .checked_add(span.length)
            .ok_or_else(|| invalid("items range overflow"))?;
        if template.get(span.offset..end).map(hash).as_deref() != Some(span.sha256.as_str())
            || !matches!(read(template, end)?, 1 | 2)
        {
            return Err(invalid(
                "self gender field differs from verified item boundary",
            ));
        }
        let mut result = template.to_vec();
        result[end..end + 4].copy_from_slice(&gender.to_le_bytes());
        Ok(result)
    }

    /// Patch only proven original spans; unrelated position/quest patches survive.
    pub fn initialization_patch(&self, self_template: &[u8]) -> io::Result<Vec<u8>> {
        if self_template.len() < 13
            || self_template.len() > MAX_CONTENT
            || self_template[..3] != [5, 0, 1]
            || self_template[7..9] != [12, 0]
            || le::u32(self_template, 3).map(|length| length as usize)
                != Some(self_template.len() - 7)
            || le::u32(self_template, 9).map(|length| length as usize)
                != Some(self_template.len() - 13)
        {
            return Err(invalid("invalid self template envelope"));
        }
        let mut result = self_template.to_vec();
        let visible = self.client_visible_state();
        for span in self.content.spans.iter().rev() {
            let end = span
                .offset
                .checked_add(span.length)
                .ok_or_else(|| invalid("inventory span overflow"))?;
            let bytes = result
                .get(span.offset..end)
                .ok_or_else(|| invalid("truncated inventory span"))?;
            if hash(bytes) != span.sha256 {
                return Err(invalid("self template inventory span differs from proof"));
            }
            let replacement = span_bytes(&visible, &span.kind, span.profile_id)?;
            result.splice(span.offset..end, replacement);
            if result.len() > MAX_CONTENT {
                return Err(invalid("patched self exceeds bounds"));
            }
        }
        let tunnel_length = (result.len() - 7) as u32;
        let payload_length = (result.len() - 13) as u32;
        result[3..7].copy_from_slice(&tunnel_length.to_le_bytes());
        result[9..13].copy_from_slice(&payload_length.to_le_bytes());
        Ok(result)
    }
}

/// A system chat line (family 15/3, the form `chat::system` sends) carrying a
/// fixed, escape-free reason. A test pins that it equals `chat`'s own.
fn refused(reason: &str) -> InventoryOutcome {
    let mut line = header(15, 3);
    line.extend((reason.len() as u32).to_le_bytes());
    line.extend(reason.as_bytes());
    line.push(1);
    InventoryOutcome {
        replies: vec![line],
        changed: false,
        ..InventoryOutcome::default()
    }
}
/// Why this player cannot put this item in this slot of this profile, if so.
fn ineligible(
    player: &EquipContext,
    item: &InventoryItem,
    definition: &Definition,
    profile_id: i32,
    slot: i32,
) -> Option<String> {
    let need = &definition.requirement;
    let Some(&rank) = player.profile_ranks.get(&profile_id) else {
        return Some("That class is not unlocked.".into());
    };
    if need.members_only && !player.member {
        return Some("This item is for members only.".into());
    }
    if need.gender != 0 && player.gender != 0 && need.gender != player.gender {
        let who = if need.gender == 1 { "boys" } else { "girls" };
        return Some(format!("This item is only for {who}."));
    }
    let min_rank = need.min_rank.max(slot_min_rank(slot));
    if rank < min_rank {
        return Some(format!("This item needs class rank {min_rank}."));
    }
    let expired = item
        .rental
        .as_ref()
        .zip(player.rental_now)
        .is_some_and(|(rental, now)| rental.expiration <= now);
    expired.then(|| "This rental has expired.".into())
}
fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn put(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend(value.to_le_bytes());
}
fn header(family: u16, opcode: u16) -> Vec<u8> {
    [family.to_le_bytes(), opcode.to_le_bytes()].concat()
}
fn read(bytes: &[u8], offset: usize) -> io::Result<i32> {
    le::i32(bytes, offset).ok_or_else(|| invalid("truncated inventory field"))
}

/// The one walk over a serialized `ClientItemDefinition` row's variable-length strings, in
/// `piece_096` `decode_items` order. Offset just past the length-prefixed string at `at`
/// (lengths count UTF-8 bytes), or `None` when the row ends first.
fn skip_text(bytes: &[u8], at: usize) -> Option<usize> {
    let length = usize::try_from(read(bytes, at).ok()?).ok()?;
    at.checked_add(4)?
        .checked_add(length)
        .filter(|end| *end <= bytes.len())
}

/// Past the model and texture strings, which follow the fixed prefix: eleven words, NoTrade
/// (44) and NoSale (45).
fn past_model_strings(bytes: &[u8]) -> Option<usize> {
    skip_text(bytes, skip_text(bytes, 46)?)
}

fn member_discount_offset(bytes: &[u8]) -> Option<usize> {
    let alias = past_model_strings(bytes)?.checked_add(48)?;
    let at = skip_text(bytes, alias)?.checked_add(1)?;
    (at.checked_add(4)? <= bytes.len()).then_some(at)
}

/// Offset of ResellValue (T434). After the model strings come GenderUsage, Type, Category,
/// MembersOnly, NonMinigame, seven effect words, SingleUse, MaxStack and IsTintable (48 bytes),
/// the tint alias, ForceDisablePreview, then MemberDiscount, VipRankRequired, RaceSetId and
/// ClientEquipReqSetId. The client agrees: `008e3760` ends with the alias (`008e2600` into
/// `+0x58`), the flag (`+0x9d`) and those four dwords (`+0xa0`..`+0xac`), and its caller
/// `00919e10` reads the next dword into `+0xf0`, the field `CanSellItem` (`00cf08d0`) tests.
pub(crate) fn resell_value_offset(bytes: &[u8]) -> Option<usize> {
    let at = member_discount_offset(bytes)?.checked_add(16)?;
    (at.checked_add(4)? <= bytes.len()).then_some(at)
}

/// Whether item class `class` is `required`'s weapon family: the same class or the same client
/// wield type (L1243).
fn same_family(wield: &BTreeMap<i32, i32>, class: i32, required: i32) -> bool {
    class == required || wield.get(&required).is_some_and(|w| wield.get(&class) == Some(w))
}

/// L1250 (A61): the first of a release-table weapon's two own ability ids; its basic is
/// `ITEM_ABILITY_BASE + 2 * definition` and its super the next. Far above every real ability id
/// (the captured ones stay under 7,000, ours under 63,000).
pub const ITEM_ABILITY_BASE: i32 = 1_000_000_000;

/// L1250 (A61): the release item table builds 3,876 combat weapons with no ability list (the
/// original table has no such column), so the weapon tab and item tooltips have nothing to show.
/// Each gets two entries, its basic and its super, with the icons of the kit it gives its job,
/// under ids `ITEM_ABILITY_BASE` maps back to it (R). Captured rows stay as live sent them. Needs
/// `opening-abilities.json` and `weapon_kits.json` beside the catalogue; without them (the item
/// table's wire pin folder) rows stay as encoded.
fn prepare_weapons(
    directory: &Path,
    definitions: &mut BTreeMap<i32, Definition>,
    captured: &BTreeSet<i32>,
    wield: &BTreeMap<i32, i32>,
    appearance_sources: &BTreeMap<i32, i32>,
) -> io::Result<()> {
    let Ok(abilities) = osfr_tools::opening_abilities::OpeningAbilities::load(directory) else {
        return Ok(());
    };
    // The owner's definition and observers' attachments must describe the same prop.
    // Never borrow the donor's dye, effects, abilities or identity.
    for (&id, &source) in appearance_sources {
        if !definitions.contains_key(&id) || captured.contains(&id) {
            continue;
        }
        let donor = definitions.get(&source)
            .filter(|d| d.slot == 7 && !d.model.is_empty() && !appearance_sources.contains_key(&source))
            .ok_or_else(|| invalid("invalid weapon appearance source"))?;
        let model = donor.model.clone();
        let texture = donor.texture.clone();
        let target = definitions.get_mut(&id).filter(|d| d.slot == 7)
            .ok_or_else(|| invalid("invalid weapon appearance target"))?;
        let end = past_model_strings(&target.bytes).ok_or_else(|| invalid("invalid weapon model strings"))?;
        target.bytes.splice(46..end, (model.len() as i32).to_le_bytes().into_iter()
            .chain(model.bytes()).chain((texture.len() as i32).to_le_bytes()).chain(texture.bytes()));
        target.model = model;
        target.texture = texture;
    }
    for definition in (definitions.values_mut()).filter(|d| d.slot == 7 && !captured.contains(&d.id)) {
        if !ability_entries(&definition.bytes).is_some_and(|entries| entries.len() == 0) {
            continue;
        }
        let class = definition.class_id;
        let weapon = weapon_identity(definition.id, &definition.bytes);
        let Some(mut entries) = abilities.weapon_entries(&weapon, |required| same_family(wield, class, required)) else {
            continue;
        };
        if let Some(icon) = read(&definition.bytes, 12).ok().and_then(weapon_image) {
            entries[0][3] = icon;
        }
        definition.bytes.truncate(definition.bytes.len() - 4);
        put(&mut definition.bytes, entries.len() as i32);
        entries.iter().flatten().for_each(|word| put(&mut definition.bytes, *word));
    }
    Ok(())
}

fn weapon_identity(item_id: i32, record: &[u8]) -> crate::encounter::kits::WeaponFacts {
    crate::encounter::kits::WeaponFacts {
        item_id,
        item_text: [read(record, 4).unwrap_or(0), read(record, 8).unwrap_or(0)],
        ..Default::default()
    }
}

/// Item icons name image sets; 36/5 and 36/13 require individual image IDs.
/// Slot-7 combat sets in item-table.json joined to Resources/Images/ImageSetMappings.txt
/// type 5 (32 px), the same size as the kit defaults. Never send a set as an image.
fn weapon_image(set: i32) -> Option<i32> {
    const IMAGES: &[(i32, i32)] = &[
        (763, 3963), (767, 3954), (796, 4118), (3099, 14104), (3100, 14110),
        (3102, 14122), (3103, 14128), (3104, 14134), (3105, 14140), (3106, 14146),
        (3107, 14152), (3109, 14164), (3110, 14170), (3111, 14176), (3112, 14182),
        (3114, 14194), (3115, 14200), (3116, 14206), (3117, 14212), (3118, 14224),
        (3120, 14230), (3121, 14236), (3122, 14242), (3123, 14248), (3125, 14260),
        (3126, 14266), (3127, 14272), (3128, 14278), (3129, 14284), (3130, 14290),
        (3131, 14296), (3132, 14302), (3133, 14308), (3134, 14314), (3145, 14365),
        (3146, 14371), (3147, 14377), (3149, 14389), (3150, 14395), (3151, 14401),
        (3152, 14407), (3153, 14413), (3157, 14434), (3158, 14440), (3159, 14446),
        (3160, 14452), (3161, 14458), (3162, 14464), (3217, 14747), (3218, 14753),
        (3219, 14759), (3220, 14765), (3221, 14771), (3229, 14813), (3253, 14957),
        (3256, 14975), (3260, 14996), (3261, 14999), (3262, 15002), (3263, 15005),
        (3577, 16871), (3738, 17866), (3739, 17872), (4044, 19284), (5872, 28445),
        (5873, 28451), (5874, 28457), (5876, 28469), (5877, 28475), (5884, 28517),
        (6235, 30192), (6236, 30195), (6251, 30204), (6256, 30201), (6257, 30198),
        (6258, 30207), (6387, 30982), (6388, 30988), (6390, 30997), (6391, 31003),
        (6392, 31009), (6394, 31021), (8427, 44864), (8428, 44870), (8429, 44876),
        (8430, 44882), (8431, 44888), (8432, 44894),
    ];
    IMAGES.binary_search_by_key(&set, |&(id, _)| id).ok().map(|i| IMAGES[i].1)
}

/// A definition row's ability list (`piece_096` `decode_abilities`; the client copies it with
/// `00a7ea40`): after ResellValue come three dwords, the stat list (a count, then 17 bytes each)
/// and the ability list (a count, then four dwords each), which ends the row. `None` unless the
/// walk ends exactly at the row's end (all 1,696 captured rows do).
fn ability_entries(bytes: &[u8]) -> Option<impl ExactSizeIterator<Item = [i32; 4]> + '_> {
    const MAX_ENTRIES: usize = 16;
    let stats = resell_value_offset(bytes)?.checked_add(16)?;
    let count = |at: usize| usize::try_from(read(bytes, at).ok()?).ok().filter(|n| *n <= MAX_ENTRIES);
    let list = stats.checked_add(4 + 17 * count(stats)?)?;
    let entries = count(list)?;
    if list + 4 + 16 * entries != bytes.len() {
        return None;
    }
    Some(bytes[list + 4..].chunks_exact(16).map(|entry| {
        std::array::from_fn(|i| {
            let at = i * 4;
            i32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
        })
    }))
}

/// `008e3760`: MemberDiscount precedes the three requirement words and
/// ResellValue. A fixed-price merchant quote must not show a second discount.
pub(crate) fn clear_member_discount(record: &mut [u8]) -> Option<()> {
    let at = resell_value_offset(record)?.checked_sub(16)?;
    record[at..at + 4].fill(0);
    Some(())
}

/// Write `worth` as a serialized definition row's ResellValue (the Sell tab's Worth), leaving
/// every other byte as it was. `None` when the row cannot carry it.
pub fn set_resell_value(record: &mut [u8], worth: u32) -> Option<()> {
    let at = resell_value_offset(record)?;
    record[at..at + 4].copy_from_slice(&i32::try_from(worth).ok()?.to_le_bytes());
    Some(())
}

fn decode_hex(value: &str) -> io::Result<Vec<u8>> {
    if value.len() % 2 != 0 || value.len() > 131_072 {
        return Err(invalid("invalid definition hex size"));
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let digit = |c: u8| match c {
                b'0'..=b'9' => Some(c - b'0'),
                b'a'..=b'f' => Some(c - b'a' + 10),
                _ => None,
            };
            Ok(
                digit(pair[0]).ok_or_else(|| invalid("invalid definition hex"))? * 16
                    + digit(pair[1]).ok_or_else(|| invalid("invalid definition hex"))?,
            )
        })
        .collect()
}
fn write_item(bytes: &mut Vec<u8>, item: &InventoryItem) -> io::Result<()> {
    // Existing self-body serialization carries the relative i32 input consumed
    // by the native reader; 38/3 uses the separate 64-bit state value below.
    let self_last_cast = i32::try_from(item.last_cast_time)
        .map_err(|_| invalid("self-body last-cast value exceeds its i32 field"))?;
    for value in [
        item.definition_id,
        item.tint,
        item.id,
        item.count as i32,
        item.consumed_count as i32,
        self_last_cast,
    ] {
        put(bytes, value);
    }
    bytes.push(u8::from(item.rental.is_some()));
    if let Some(rental) = &item.rental {
        bytes.extend(rental.expiration.to_le_bytes());
        put(bytes, rental.upsells);
        put(bytes, rental.bundle_id);
    }
    put(bytes, item.record_tail());
    bytes.push(u8::from(item.activate_enabled));
    Ok(())
}
fn span_bytes(state: &InventoryState, kind: &str, profile_id: i32) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match kind {
        "coins" if profile_id == 0 => put(&mut bytes, state.coins as i32),
        "items" if profile_id == 0 => {
            put(&mut bytes, state.items.len() as i32);
            for item in &state.items {
                write_item(&mut bytes, item)?;
            }
        }
        "equipment" if profile_id > 0 => {
            let entries: Vec<_> = state
                .equipment
                .iter()
                .filter(|entry| entry.profile_id == profile_id)
                .collect();
            put(&mut bytes, entries.len() as i32);
            for entry in entries {
                put(&mut bytes, entry.slot);
                put(&mut bytes, entry.item_id);
                put(&mut bytes, entry.category);
            }
        }
        _ => return Err(invalid("unknown inventory span kind")),
    }
    Ok(bytes)
}
fn item_update(item: &InventoryItem) -> Vec<u8> {
    v2_fixes::encode_item_update_v2(v2_fixes::ItemUpdateV2 {
        item_id: item.id,
        count: item.count as i32,
        item_bar_slot: -1,
        consumed_count: item.consumed_count as i32,
        stored_count: item.stored_count as i32,
        // An owned item sends the null time (0); sending its last-cast value (0x7fffffff) made
        // every stack update a Rental with 4099 days left (T887).
        rental_expiration: item.rental.as_ref().map_or(0, |rental| rental.expiration),
    })
}
/// The owner puts `item` on in its own slot: 38/5, then the 35/6 that everybody sees.
fn worn_packets(player: u64, item: &InventoryItem, definition: &Definition, profile_id: i32) -> Vec<Vec<u8>> {
    let mut reply = header(38, 5);
    put(&mut reply, item.id);
    write_attachment(&mut reply, definition, item.tint, definition.slot);
    put(&mut reply, profile_id);
    put(&mut reply, definition.class_id);
    reply.push(1);
    let mut visible = header(35, 6);
    visible.extend(player.to_le_bytes());
    put(&mut visible, item.id);
    write_attachment(&mut visible, definition, item.tint, definition.slot);
    put(&mut visible, profile_id);
    put(&mut visible, 0);
    put(&mut visible, definition.wield_type);
    vec![reply, visible]
}

/// One attachment row from a definition and an instance tint, on the same wire fields every
/// attachment packet uses (three strings, tint, effect, slot).
fn attachment_row(
    definition: &Definition,
    tint: i32,
    slot: i32,
) -> crate::startup_world::NpcAttachment {
    crate::startup_world::NpcAttachment {
        model_name: definition.model.clone(),
        texture_alias: definition.texture.clone(),
        tint_alias: definition.tint_alias.clone(),
        tint_id: if tint == 0 {
            definition.default_tint
        } else {
            tint
        },
        composite_effect_id: definition.effect,
        slot,
    }
}

fn write_attachment(bytes: &mut Vec<u8>, definition: &Definition, tint: i32, slot: i32) {
    crate::startup_world::write_npc_attachment(bytes, &attachment_row(definition, tint, slot));
}

/// T530: one 35/6 `PlayerUpdatePacketEquipItemChange` for `actor_guid`, in the order the client's
/// reader `0090a1f0` consumes: the actor, the item id, the six attachment fields, the profile id,
/// a word the client reads but the server leaves 0, and the wield type. `attachment` `None` clears
/// `slot`: item 0 selects the client's removal branch (`0092f540` case 6 -> `sub_96B970`) and the
/// empty model, texture and tint alias match the player's own unequip broadcast
/// (`gameplay::item_requests::item_change_packet`). The caller owns the actor guid and the profile, so a pet can
/// send its own actor and active profile.
pub fn equip_change_packet(
    actor_guid: u64,
    item_id: i32,
    attachment: Option<&crate::startup_world::NpcAttachment>,
    slot: i32,
    profile: i32,
) -> Vec<u8> {
    let mut bytes = header(35, 6);
    bytes.extend(actor_guid.to_le_bytes());
    put(&mut bytes, item_id);
    let cleared = crate::startup_world::NpcAttachment {
        slot,
        ..Default::default()
    };
    crate::startup_world::write_npc_attachment(&mut bytes, attachment.unwrap_or(&cleared));
    put(&mut bytes, profile);
    put(&mut bytes, 0);
    put(&mut bytes, 0);
    bytes
}
