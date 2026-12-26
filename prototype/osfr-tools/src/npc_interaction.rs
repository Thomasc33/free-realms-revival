//! Content-backed NPC interaction state for the restoration server.
//!
//! Native evidence: command 26/9 interaction-list reader `00aa2360` -> `00aa2220` ->
//! `00aa1600`/`00aa04d0`; choice request 26/10 constructor `00a36f80` and sender
//! `00a39090`; NPC request 26/8 constructor `008b6bc0` and sender `0092efe0`.
//! Merchant messages are family 66/subtypes 42-46 in dispatcher `00b48a10`.
//! See `notes/Research/NPC Interaction.md` for recovered fields and limits.

use osfr_tools::{
    coin_shop::{
        CoinShop, CoinShopOutcome, RESULT_FAILURE, RESULT_INVALID_MERCHANT,
        RESULT_SERVICE_UNAVAILABLE,
    },
    content::NpcRole,
    le,
    profiles::Trainer,
    quest_engine::{QuestDenial, QuestEngine, QuestOutcome, QuestStatus},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(not(test))]
use crate::world::OPEN_WORLD_ZONE;
#[cfg(test)]
const OPEN_WORLD_ZONE: u32 = 0; // Mirrors world::OPEN_WORLD_ZONE for standalone source tests.

// Actor, local warpstone and arrival text in client locale order 4675–4680.
pub(crate) const MERCHANT_STOPS: [(u64, i32, &str); 6] = [
    (9_500_000_569, 13, "Seaside"),
    (9_500_000_739, 3, "Snowhill"),
    (9_500_000_113, 4, "Briarwood"),
    (9_500_000_014, 16, "Blackspore"),
    (9_500_000_376, 14, "Merry Vale"),
    (9_500_000_811, 152, "Sunstone Valley"),
];

const NPC_FAMILY: u16 = 26;
const INTERACTION_LIST: u16 = 9;
const INTERACTION_SELECT: u16 = 10;
const NPC_INTERACT: u16 = 8;
const MERCHANT_FAMILY: u16 = 66;
const MERCHANT_LIST: u16 = 42;
const MERCHANT_BUY: u16 = 43;
const MERCHANT_HIDE: u16 = 46;
const QUEST_FAMILY: u16 = 49;
const QUEST_OFFER: i32 = 1;
const COIN_STORE_FAMILY: u16 = 165;
const COIN_STORE_BUY: u16 = 4;
const COIN_STORE_SELL: u16 = 5;
const COIN_STORE_BUY_BACK: u16 = 12;
const COIN_STORE_MERCHANT_LIST: u16 = 10;
const TALK_STRING_ID: u32 = 3300;
// Supplied locale-id-to-text export: locale row 8075 is exactly "Goodbye".
const GOODBYE_STRING_ID: u32 = 8075;
// Client Global.Text.30139: Coin Shop. Distinguish buying from Talk on a dual-role NPC.
const SHOP_STRING_ID: u32 = 30_139;
// (R) The existing server reach is 12 m. Native prompt acquisition has separate client rules.
pub const INTERACTION_RADIUS: f64 = 12.0;
const MAX_NPC_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_NPC_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_NPCS: usize = 20_000;
const MAX_MENU_OPTIONS: usize = 128;
const MAX_NAME_BYTES: usize = 1024;
const MAX_STORES_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STORE_ITEMS: usize = 100_000;
const MAX_VENDOR_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_VENDOR_ITEMS: usize = 100_000;
const MAX_WIRE_PACKET_BYTES: usize = 16 * 1024 * 1024;
const MAX_MERCHANT_STRING_BYTES: usize = 64 * 1024;
const MAX_QUEST_BUNDLE_BYTES: usize = 1024 * 1024;

/// (R) 26/6 response ids of a greeter's explainer rows (T773). 300 is the Goodbye row and
/// 301 the quest-offer row, so the free ids start above both; the client stores the clicked
/// row's dword 1 and echoes it (`009f6aa0` reads `this+4+index`).
pub const EXPLAIN_CHOICE_RESPONSE_BASE: i32 = 310;
/// (R) Content bound on a greeter's pages: a dialog without a quest row has five response
/// buttons (`wndDialog.xml` btn0..btn4), one of them Goodbye, so four pages fit.
pub const MAX_EXPLAIN_TOPICS: usize = 4;
/// The client dialog window has five response buttons (`wndDialog.xml` btn0..btn4) and
/// `009f5ae0` stops filling them after five. Every 26/3 row budget is measured against it.
const MAX_DIALOGUE_CHOICES: usize = 5;
/// (R) The Goodbye row's response id; 300 is the close row the client echoes in 26/6.
pub const GOODBYE_CHOICE_RESPONSE: i32 = 300;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NpcAction {
    Talk,
    TurnInQuest {
        quest_id: u32,
    },
    Shop,
    /// (R) Start the solo kart race (W149). Offered only by NPCs named in `kart_gates.json`.
    Race,
    /// (R) Start the solo demolition derby. Offered only by NPCs named in `derby_gates.json`.
    Derby,
    /// (R) Open the Kart & Demo Derby Garage. Offered only by the mechanics in `kart_garage.json`.
    Garage,
    /// (R) L932: start this soccer row. Offered only by NPCs named in `soccer.json` `gates`.
    Soccer {
        game: u32,
    },
    /// (R) Duel this card deck: offered by the deck's own NPC (`card_game.json` `npc_decks`).
    CardDuel {
        activity: u32,
    },
    /// (R) Buy a booster or starter deck (`card_game.json` `packs.sales`).
    BuyCardPack {
        item_id: i32,
        coins: u32,
    },
    /// (R) Dig here: a dig site's own Artifact Hunt board (`dig_sites.json`).
    DigSite {
        game: u32,
    },
    /// (R) Go fishing (W160). Offered only by NPCs named in `fishing_spots.json`.
    Fish,
    /// (R) Play this Tower Defense game. Offered only by its tables, `tower_defense.json` `tables`.
    TowerDefense {
        game: u32,
    },
    /// (R) Sail a Pirate's Plunder match in this arena. Offered by the dock's book stands.
    Pirates {
        arena: u32,
    },
    /// (R) Play this board game. Offered by the world's game tables, `board_tables.json`.
    /// Open this lobby's list of games.
    Lobby {
        lobby_type: u32,
    },
    BoardGame {
        game: u32,
    },
    /// (R) Learn a job from its trainer (W176). Offered only by NPCs named in `job_trainers.json`.
    Learn {
        profile: i32,
    },
    /// L937: an in-world challenge. Offered only by the giver named in `world_challenges.json`.
    Challenge {
        id: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InteractionOption {
    pub id: i32,
    pub action: NpcAction,
    pub string_id: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InteractionMenu {
    pub npc_id: u64,
    pub options: Vec<InteractionOption>,
    /// Exact family 26/subtype 9 reader layout. (R) npc_id is the content key until runtime GUID
    /// mapping is supplied by the lead.
    pub packet: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantItem {
    pub item_id: i32,
    /// Always `Some` in a [`MerchantWindow`]: a row without a price is not stock and is not
    /// listed. Optional because the price the client displays comes from the item definition.
    pub purchase_price_coins: Option<u32>,
    pub tint_group_id: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantWindow {
    pub npc_id: u64,
    /// Human-readable vendor stock evidence from the region NPC content record.
    pub stock_description: Option<String>,
    /// (R) Region stock has prose names but no item IDs; only explicit mapped IDs are listed.
    pub items: Vec<MerchantItem>,
}

/// One greeter explainer page: a short row label and the dialog body it opens. Both are
/// `Global.Text` ids from the stock client locale; the server never sends the text. Which
/// pages a greeter offers is a data decision (R).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplainTopic {
    /// Response id the client echoes in 26/6.
    pub response_id: i32,
    /// `Global.Text` id of the response row's label.
    pub label_string_id: u32,
    /// `Global.Text` id of the body shown when the row is chosen.
    pub body_string_id: u32,
}

/// One greeter page the open dialogue offered: the body to show and the exact 26/3 rows
/// to re-send, so a replay cannot invent or drop a row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DialoguePage {
    /// The content NPC key, for the trace event.
    pub(crate) content_key: u64,
    /// The runtime actor the Talk named; the replay's dialog camera target.
    pub(crate) runtime_guid: u64,
    /// `Global.Text` id of the page body the client shows.
    pub(crate) body_string_id: u32,
    /// The rows the client already has, in wire order.
    pub(crate) rows: Vec<[u32; 5]>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DialogueContext {
    pub body_string_id: Option<u32>,
    /// Content-backed quest title IDs the client can resolve; no generic dialogue body was found.
    pub quest_title_string_ids: Vec<u32>,
    /// (R) A greeter's explainer rows (T773), in `explainer_topics` content order; empty for
    /// an NPC with no such rows.
    pub explainer_topics: Vec<ExplainTopic>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum NpcInteractionError {
    UnknownNpc,
    OutOfRange,
    WrongZone,
    MissingPosition,
    NoInteraction,
    NoOpenShop,
    InvalidOption,
    WrongMerchant,
    InvalidPacket,
    NeedsQuestEngine,
    CoinShop(io::ErrorKind),
}

/// A world table: not a person, so it has no row in `npcs/`, only what a click needs.
#[derive(Clone, Debug, PartialEq)]
pub struct TableMenu {
    pub name: String,
    pub position: [f32; 3],
    /// A game id and its name id per row.
    pub games: Vec<(u32, u32)>,
    /// Each lobby type and its row's name id, for a table that has game lists.
    pub lobbies: Vec<(u32, u32)>,
}

/// The Tower Defense tables by NPC content key.
pub type TableMenus = BTreeMap<u64, TableMenu>;

pub enum NpcSelection {
    Talk(DialogueContext),
    Quest(QuestOutcome),
    Shop(MerchantWindow),
    /// The caller decides whether the race may start (`KartGateway::admit`).
    Race,
    /// The caller decides whether the derby may start (`DerbyGateway::admit`).
    Derby,
    /// The caller opens the garage or refuses (`Gameplay::begin_garage`).
    Garage,
    /// The caller decides whether this row may start (`Gameplay::begin_soccer_gate`).
    Soccer(u32),
    CardDuel(u32),
    BuyCardPack {
        item_id: i32,
        coins: u32,
    },
    DigSite(u32),
    /// The caller decides whether the trip may start (`FishingService::enter`).
    Fish,
    /// The caller offers this game (`Gameplay::begin_tower_defense`).
    TowerDefense(u32),
    /// The caller decides whether the match may start (`Gameplay::begin_pirates`).
    Pirates(u32),
    /// The caller offers this game (`Gameplay::begin_board_game`).
    BoardGame(u32),
    /// The caller opens this lobby's list.
    Lobby(u32),
    /// The caller decides whether the job is taught (`Profiles::learn`).
    Learn(Trainer),
    /// The caller decides whether the challenge may start (`Gameplay::begin_world_challenge`).
    Challenge(u32),
}

impl NpcContent {
    /// Props that answer a click: they are not people, so `npcs/` has no row for them.
    fn add_props(&mut self, props: &TableMenus) {
        for (&npc_id, prop) in props {
            self.npcs.entry(npc_id).or_insert_with(|| NpcRecord {
                npc_id,
                name: prop.name.clone(),
                position: Some(prop.position),
                ..NpcRecord::default()
            });
        }
    }
}

#[derive(Deserialize)]
struct NpcRegionFile {
    schema_version: u32,
    records: Vec<NpcRecord>,
}

#[derive(Clone, Default, Deserialize)]
struct NpcRecord {
    npc_id: u64,
    name: String,
    #[serde(default)]
    zone_id: Option<u32>,
    /// P-housing: the lot scene this NPC stands in (`houses.json` `zone_id`); reachable only
    /// from inside that lot, and no world pin is known for it.
    #[serde(default)]
    house_zone_id: Option<u32>,
    #[serde(default)]
    position: Option<[f32; 3]>,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    quest_ids_given: Vec<u32>,
    #[serde(default)]
    quests_given_text: Vec<String>,
    #[serde(default)]
    quests_given: Vec<NpcQuest>,
    #[serde(default)]
    quests_accepted: Vec<NpcQuest>,
    #[serde(default)]
    vendor_stock: Option<String>,
    /// AANbmfy98CE 1:26–2:04: highest IDs first at Hess. Do not reorder unrelated shops.
    #[serde(default)]
    vendor_descending_ids: bool,
    /// Locale id of the NPC's greeting, shown as the dialog body when nothing else
    /// speaks (e.g. Samantha 24940 = guide hash 1591220599, via lab/reports/locale-id-map.json).
    #[serde(default)]
    greeting_string_id: Option<u32>,
    /// The world actor opens an activity menu, not a conversation.
    #[serde(default)]
    challenge_prop: bool,
    /// (R) T773: the greeter's tips pages, sent as extra 26/3 response rows after the
    /// greeting. Array order fixes each row's response id.
    #[serde(default)]
    explainer_topics: Vec<NpcExplainTopic>,
}

/// One `explainer_topics` row: the label of a tips row and the page it opens.
#[derive(Clone, Deserialize)]
struct NpcExplainTopic {
    label_string_id: u32,
    body_string_id: u32,
}

#[derive(Clone, Deserialize)]
struct NpcQuest {
    #[serde(default)]
    quest_id: Option<u32>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    title_string_id: Option<u32>,
}

#[derive(Deserialize)]
struct StoreFile {
    schema_version: u32,
    items: Vec<StorePrice>,
}

#[derive(Deserialize)]
struct VendorFile {
    schema_version: u32,
    vendors: Vec<VendorRecord>,
}

#[derive(Deserialize)]
struct VendorRecord {
    npc_id: u64,
    #[serde(default)]
    item_ids: Vec<i32>,
}

#[derive(Clone, Deserialize)]
struct StorePrice {
    item_id: i32,
    tint_group_id: Option<u32>,
    #[serde(default)]
    purchase_price_coins: Option<u32>,
    #[serde(default)]
    sell_price_coins: Option<u32>,
}

#[derive(Clone)]
struct ActiveInteraction {
    npc_id: u64,
    /// A live menu belongs to one body, even if another spawn shares its content key.
    /// Catalogue-only interactions have no world actor to follow.
    runtime_guid: Option<u64>,
    position: Option<[f32; 3]>,
    options: Vec<InteractionOption>,
    shop_open: bool,
    /// (R) The 26/3 this Talk actually sent, so a 26/6 can only replay what the client was
    /// shown. Cleared with the interaction.
    dialogue: Option<OpenDialogue>,
}

/// The rows one Talk 26/3 carried and the page body behind each explainer row.
#[derive(Clone)]
struct OpenDialogue {
    /// The runtime actor the Talk named. The client clicked that actor, so the replay's
    /// dialog camera target must stay on it even when it differs from the content key.
    runtime_guid: u64,
    /// The rows exactly as encoded, in wire order.
    rows: Vec<[u32; 5]>,
    /// The explainer rows among them, with the body each one opens.
    pages: Vec<ExplainTopic>,
    /// (R) T844: a page replay answered the row with the dialog close, and the client
    /// echoes that close (handler `00aa0870` -> `009f6890` sends its own 26/4 while it
    /// hides) before the page 26/3 can be shown again. That echo is not the player
    /// leaving, so it must not end the interaction; the next 26/4 is the player's.
    close_echo_expected: bool,
}

#[derive(Deserialize)]
struct MenuIconFile {
    schema_version: u32,
    icons: MenuIcons,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct MenuIcons {
    talk: NonZeroU16,
    turn_in_quest: NonZeroU16,
    shop: NonZeroU16,
    race: NonZeroU16,
    derby: NonZeroU16,
    derby_lobby: NonZeroU16,
    garage: NonZeroU16,
    soccer: NonZeroU16,
    card_duel: NonZeroU16,
    buy_card_pack: NonZeroU16,
    dig_site: NonZeroU16,
    fish: NonZeroU16,
    tower_defense: NonZeroU16,
    pirates: NonZeroU16,
    board_game: NonZeroU16,
    board_lobby: NonZeroU16,
    learn: NonZeroU16,
    challenge: NonZeroU16,
}

impl MenuIcons {
    fn for_action(&self, action: &NpcAction, derby_lobby: Option<(u32, u32)>) -> i32 {
        let image = match action {
            NpcAction::Talk => self.talk,
            NpcAction::TurnInQuest { .. } => self.turn_in_quest,
            NpcAction::Shop => self.shop,
            NpcAction::Race => self.race,
            NpcAction::Derby => self.derby,
            NpcAction::Garage => self.garage,
            NpcAction::Soccer { .. } => self.soccer,
            NpcAction::CardDuel { .. } => self.card_duel,
            NpcAction::BuyCardPack { .. } => self.buy_card_pack,
            NpcAction::DigSite { .. } => self.dig_site,
            NpcAction::Fish => self.fish,
            NpcAction::TowerDefense { .. } => self.tower_defense,
            NpcAction::Pirates { .. } => self.pirates,
            NpcAction::BoardGame { .. } => self.board_game,
            NpcAction::Lobby { lobby_type } => {
                if *lobby_type == crate::soccer_entry::SOCCER_LOBBY {
                    self.soccer
                } else if derby_lobby.is_some_and(|(kind, _)| kind == *lobby_type) {
                    self.derby_lobby
                } else {
                    self.board_lobby
                }
            }
            NpcAction::Learn { .. } => self.learn,
            NpcAction::Challenge { .. } => self.challenge,
        };
        i32::from(image.get())
    }
}

/// The loaded NPC, price and vendor-stock tables. Immutable after [`NpcInteraction::load`];
/// shared through an `Arc` so cloning a `Gameplay` per request stays cheap.
#[derive(Clone)]
struct NpcContent {
    npcs: BTreeMap<u64, NpcRecord>,
    /// `townsfolk_lines.json`: text ids for a talk with nothing else to say.
    idle_lines: BTreeMap<u64, Vec<u32>>,
    menu_icons: Option<MenuIcons>,
    prices: BTreeMap<i32, StorePrice>,
    /// (R) The NPC `vendor` role and this explicit `vendors.json` item list together authorize
    /// which priced items an NPC may sell (see `load`).
    vendor_items: BTreeMap<u64, BTreeSet<i32>>,
    /// (R) NPCs whose menu lists the kart race, and the label's locale id.
    race_gates: BTreeSet<u64>,
    race_string_id: u32,
    /// (R) NPCs whose menu lists the demolition derby, and the label's locale id.
    derby_gates: BTreeSet<u64>,
    derby_string_id: u32,
    /// The derby's game lobby on its gates: the lobby type and the option's label.
    derby_lobby: Option<(u32, u32)>,
    /// (R) The mechanics whose menu opens the garage, and the label's locale id.
    garage_gates: BTreeSet<u64>,
    garage_string_id: u32,
    /// (R) L932: NPCs whose menu offers a soccer match, and the label's locale id.
    soccer_gates: BTreeSet<u64>,
    /// The rows a gate lists: game id, name id.
    soccer_rows: Vec<(u32, u32)>,
    card_duels: std::collections::HashMap<u64, Vec<(u32, u32, u32)>>,
    card_packs: std::collections::HashMap<u64, Vec<(i32, u32, u32)>>,
    dig_sites: std::collections::HashMap<u64, (u32, u32)>,
    tower_defense_tables: TableMenus,
    /// The dock's book stands; each row is an arena and its label.
    pirates_stands: TableMenus,
    /// The world's game tables; each row is a board game and its label.
    board_tables: TableMenus,
    /// (R) NPCs whose menu offers a fishing trip, and the label's locale id (W160).
    fish_gates: BTreeSet<u64>,
    fish_string_id: u32,
    /// (R) Jobs each NPC teaches (W176).
    job_trainers: BTreeMap<u64, Vec<Trainer>>,
    /// L937: the challenges each NPC offers, as `(MiniGameData id, menu label locale id)`.
    challenge_gates: BTreeMap<u64, Vec<(u32, u32)>>,
}

/// One player's NPC session: the shared content plus the menu or shop they have open.
/// `Gameplay` owns this value so a refused request rolls the open menu back with the rest
/// of the staged state instead of leaving it consumed.
#[derive(Clone)]
pub struct NpcInteraction {
    content: Arc<NpcContent>,
    active: Option<ActiveInteraction>,
    /// How many idle lines each person has said to this player. Never saved.
    idle_said: BTreeMap<u64, usize>,
    // Live sessions only. Content inspection still sees the entire catalogue.
    visit: Option<(u64, [i32; 5])>,
    /// T538: the last 26/8 named an actor this router does not own (a player menu or a
    /// world-event actor), so a following 26/6 is that route's, not a dialogue's here.
    foreign_click: bool,
    /// P-housing: the player is inside a lot (the housing session sets it on entry and clears it
    /// on leaving or a reconnect). Then only a row standing in that lot (`house_zone_id`) is in
    /// reach; continent rows are not, whatever their regional label.
    in_house: bool,
}

impl NpcInteraction {
    pub fn load(npc_dir: &Path, stores_path: &Path) -> io::Result<Self> {
        if !npc_dir.is_dir() {
            return Err(invalid("NPC content path is not a directory"));
        }
        let mut files: Vec<PathBuf> = fs::read_dir(npc_dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        files.sort();
        if files.is_empty() {
            return Err(invalid("NPC content directory has no JSON files"));
        }

        let mut total_bytes = 0u64;
        let limit = MAX_NPC_TOTAL_BYTES + npc_dir.parent().map_or(0, crate::mods::room);
        let mut npcs = BTreeMap::new();
        for path in files {
            let bytes = read_bounded(&path, MAX_NPC_FILE_BYTES)?;
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if total_bytes > limit {
                return Err(invalid("NPC content exceeds 64 MiB"));
            }
            let region: NpcRegionFile = serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            if region.schema_version != 1 {
                return Err(invalid("unsupported NPC content schema"));
            }
            for npc in region.records {
                validate_npc(&npc)?;
                if npcs.insert(npc.npc_id, npc).is_some() {
                    return Err(invalid("duplicate NPC content ID"));
                }
                if npcs.len() > MAX_NPCS {
                    return Err(invalid("NPC content exceeds 20,000 records"));
                }
            }
        }

        let bytes = read_bounded(stores_path, MAX_STORES_BYTES)?;
        let store: StoreFile = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if store.schema_version != 1 || store.items.len() > MAX_STORE_ITEMS {
            return Err(invalid("unsupported or oversized store catalogue"));
        }
        let mut prices = BTreeMap::new();
        for price in store.items {
            if price.item_id <= 0
                || price
                    .purchase_price_coins
                    .into_iter()
                    .chain(price.sell_price_coins)
                    .any(|value| value > i32::MAX as u32)
                || prices.insert(price.item_id, price).is_some()
            {
                return Err(invalid("invalid or duplicate store price row"));
            }
        }
        let content_dir = npc_dir
            .parent()
            .ok_or_else(|| invalid("NPC content directory has no parent"))?;
        let menu_icons = match read_bounded(&content_dir.join("npc_menu_icons.json"), 64 * 1024) {
            Ok(bytes) => {
                let file: MenuIconFile = serde_json::from_slice(&bytes)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if file.schema_version != 1 {
                    return Err(invalid("unsupported NPC menu icon schema"));
                }
                Some(file.icons)
            }
            // Older content packs shipped text-only menus.
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let mut idle_lines = BTreeMap::new();
        for (key, person) in crate::townsfolk_lines::load(content_dir)? {
            // A bystander has no NPC row: it only talks, from where its body stands.
            if person.spawn_guid.is_some() {
                npcs.entry(key).or_insert_with(|| NpcRecord {
                    npc_id: key,
                    name: person.name,
                    ..NpcRecord::default()
                });
            }
            idle_lines.insert(key, person.string_ids);
        }
        let vendor_path = content_dir.join("vendors.json");
        let vendor_bytes = read_bounded(&vendor_path, MAX_VENDOR_FILE_BYTES)?;
        let vendor_file: VendorFile = serde_json::from_slice(&vendor_bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if vendor_file.schema_version != 1 || vendor_file.vendors.len() > MAX_NPCS {
            return Err(invalid("unsupported or oversized vendor stock file"));
        }
        let mut vendor_items = BTreeMap::new();
        let mut total_vendor_items = 0usize;
        for vendor in vendor_file.vendors {
            let npc = npcs
                .get(&vendor.npc_id)
                .ok_or_else(|| invalid("vendor stock references an unknown NPC"))?;
            let item_count = vendor.item_ids.len();
            total_vendor_items = total_vendor_items.saturating_add(item_count);
            // (R) This content role and explicit item list authorize which NPC may sell which
            // priced items. The native client does not provide this server authorization rule.
            if !has_role(npc, NpcRole::Vendor)
                || total_vendor_items > MAX_VENDOR_ITEMS
                || vendor
                    .item_ids
                    .iter()
                    .any(|id| *id <= 0 || !prices.contains_key(id))
            {
                return Err(invalid("invalid vendor stock mapping"));
            }
            let stock: BTreeSet<i32> = vendor.item_ids.into_iter().collect();
            if stock.len() != item_count || vendor_items.insert(vendor.npc_id, stock).is_some() {
                return Err(invalid("duplicate vendor stock mapping"));
            }
        }
        Ok(Self {
            content: Arc::new(NpcContent {
                npcs,
                idle_lines,
                menu_icons,
                prices,
                vendor_items,
                race_gates: BTreeSet::new(),
                race_string_id: 0,
                derby_gates: BTreeSet::new(),
                derby_string_id: 0,
                derby_lobby: None,
                garage_gates: BTreeSet::new(),
                garage_string_id: 0,
                soccer_gates: BTreeSet::new(),
                soccer_rows: Vec::new(),
                card_duels: std::collections::HashMap::new(),
                card_packs: std::collections::HashMap::new(),
                dig_sites: std::collections::HashMap::new(),
                tower_defense_tables: BTreeMap::new(),
                pirates_stands: BTreeMap::new(),
                board_tables: BTreeMap::new(),
                fish_gates: BTreeSet::new(),
                fish_string_id: 0,
                job_trainers: BTreeMap::new(),
                challenge_gates: BTreeMap::new(),
            }),
            active: None,
            idle_said: BTreeMap::new(),
            visit: None,
            foreign_click: false,
            in_house: false,
        })
    }

    /// (R) List the kart race in these NPCs' menus. Returns the ids that are not NPC content, so a
    /// stale gate list degrades to a logged no-op instead of failing the world load.
    pub fn set_race_gates(&mut self, npcs: &[u64], string_id: u32) -> Vec<u64> {
        let (known, unknown): (Vec<u64>, Vec<u64>) = npcs
            .iter()
            .partition(|npc| self.content.npcs.contains_key(*npc));
        let content = Arc::make_mut(&mut self.content);
        content.race_gates = known.into_iter().collect();
        content.race_string_id = string_id;
        unknown
    }

    /// (R) List the demolition derby in these NPCs' menus. Returns unknown content keys like
    /// [`Self::set_race_gates`].
    pub fn set_derby_gates(&mut self, npcs: &[u64], string_id: u32) -> Vec<u64> {
        let (known, unknown): (Vec<u64>, Vec<u64>) = npcs
            .iter()
            .partition(|npc| self.content.npcs.contains_key(*npc));
        let content = Arc::make_mut(&mut self.content);
        content.derby_gates = known.into_iter().collect();
        content.derby_string_id = string_id;
        unknown
    }

    /// List the derby's game lobby under the derby on its gates ("click on the demo derby icon at
    /// the turnstiles and choose the 'Demo Derby Lobby'", freerealms.com 2009); none lists none.
    /// With a lobby beside it the solo match takes its own label, `solo_name`.
    pub fn set_derby_lobby(&mut self, lobby_type: u32, name: u32, solo_name: u32) {
        let content = Arc::make_mut(&mut self.content);
        content.derby_lobby = Some((lobby_type, name));
        content.derby_string_id = solo_name;
    }

    /// (R) List the garage in these mechanics' menus. Returns unknown content keys like
    /// [`Self::set_race_gates`].
    pub fn set_garage_gates(&mut self, npcs: &[u64], string_id: u32) -> Vec<u64> {
        let (known, unknown): (Vec<u64>, Vec<u64>) = npcs
            .iter()
            .partition(|npc| self.content.npcs.contains_key(*npc));
        let content = Arc::make_mut(&mut self.content);
        content.garage_gates = known.into_iter().collect();
        content.garage_string_id = string_id;
        unknown
    }

    /// (R) L932: List these soccer rows in these NPCs' menus. Returns unknown content keys like
    /// [`Self::set_race_gates`].
    pub fn set_soccer_gates(&mut self, npcs: &[u64], rows: Vec<(u32, u32)>) -> Vec<u64> {
        let (known, unknown): (Vec<u64>, Vec<u64>) = npcs
            .iter()
            .partition(|npc| self.content.npcs.contains_key(*npc));
        let content = Arc::make_mut(&mut self.content);
        content.soccer_gates = known.into_iter().collect();
        content.soccer_rows = rows;
        unknown
    }

    /// (R) The card decks each NPC offers; returns the NPCs the content does not know.
    pub fn set_card_duels(&mut self, duels: Vec<(u64, Vec<(u32, u32, u32)>)>) -> Vec<u64> {
        let unknown = duels
            .iter()
            .map(|(npc, _)| *npc)
            .filter(|npc| !self.content.npcs.contains_key(npc))
            .collect();
        Arc::make_mut(&mut self.content).card_duels = duels.into_iter().collect();
        unknown
    }

    /// (R) The card packs each NPC sells; returns the NPCs the content does not know.
    pub fn set_card_packs(&mut self, packs: Vec<(u64, Vec<(i32, u32, u32)>)>) -> Vec<u64> {
        let unknown = packs
            .iter()
            .map(|(npc, _)| *npc)
            .filter(|npc| !self.content.npcs.contains_key(npc))
            .collect();
        Arc::make_mut(&mut self.content).card_packs = packs.into_iter().collect();
        unknown
    }

    /// Register menu keys and direct props. A bound tripod may also open the
    /// ordinary hunt if its regional key names a dig site, not an unrelated NPC.
    pub fn set_dig_sites(
        &mut self,
        sites: &[crate::artifact_hunt::DigSite],
        world: Option<&crate::world::NpcVisibility>,
    ) -> Vec<u64> {
        let content = Arc::make_mut(&mut self.content);
        content.dig_sites.clear();
        let mut unknown = Vec::new();
        let is_site = |key| {
            content.npcs.contains_key(&key) && sites.iter().any(|site| site.npc_id == key)
        };
        for site in sites {
            let target = site.npc_id;
            if content.npcs.contains_key(&target)
                || world.is_some_and(|view| view.has_world_prop(target, is_site))
            {
                content.dig_sites.insert(target, (site.game_id, site.name_id));
            } else {
                unknown.push(target);
            }
        }
        unknown
    }

    /// C10: the game a dig site starts, for its content NPC or its world prop alike.
    pub fn dig_site_game(&self, npc: u64) -> Option<u32> {
        self.content.dig_sites.get(&npc).map(|&(game, _)| game)
    }

    /// (R) Make each Tower Defense table clickable, its games listed in its menu.
    pub fn set_tower_defense_tables(&mut self, tables: &TableMenus) {
        let content = Arc::make_mut(&mut self.content);
        content.add_props(tables);
        content.tower_defense_tables.clone_from(tables);
    }

    /// (R) Make each of the dock's book stands clickable, its arenas listed in its menu.
    pub fn set_pirates_stands(&mut self, stands: &TableMenus) {
        let content = Arc::make_mut(&mut self.content);
        content.add_props(stands);
        content.pirates_stands.clone_from(stands);
    }

    /// (R) Make each game table clickable, its board games listed in its menu.
    pub fn set_board_tables(&mut self, tables: &TableMenus) {
        let content = Arc::make_mut(&mut self.content);
        content.add_props(tables);
        content.board_tables.clone_from(tables);
    }

    /// (R) List a fishing trip in these NPCs' menus (W160). Returns the ids that are not NPC
    /// content, like [`Self::set_race_gates`].
    pub fn set_fish_gates(&mut self, npcs: &[u64], string_id: u32) -> Vec<u64> {
        let (known, unknown): (Vec<u64>, Vec<u64>) = npcs
            .iter()
            .partition(|npc| self.content.npcs.contains_key(*npc));
        let content = Arc::make_mut(&mut self.content);
        content.fish_gates = known.into_iter().collect();
        content.fish_string_id = string_id;
        unknown
    }

    /// L937: list each `(giver, challenge id, label locale id)` in the giver's menu. Returns the
    /// givers that are not NPC content, like [`Self::set_race_gates`].
    pub fn set_challenge_gates(&mut self, offers: &[(u64, u32, u32)]) -> Vec<u64> {
        let content = Arc::make_mut(&mut self.content);
        content.challenge_gates.clear();
        let mut unknown = Vec::new();
        for &(giver, id, label) in offers {
            if content.npcs.contains_key(&giver) {
                content
                    .challenge_gates
                    .entry(giver)
                    .or_default()
                    .push((id, label));
            } else if !unknown.contains(&giver) {
                unknown.push(giver);
            }
        }
        unknown
    }

    /// (R) List "Learn <job>" in these trainers' menus (W176). Returns the NPC ids that are not NPC
    /// content, like [`Self::set_race_gates`].
    pub fn set_job_trainers(&mut self, trainers: Vec<Trainer>) -> Vec<u64> {
        let content = Arc::make_mut(&mut self.content);
        content.job_trainers.clear();
        let mut unknown = Vec::new();
        for trainer in trainers {
            if content.npcs.contains_key(&trainer.npc) {
                content
                    .job_trainers
                    .entry(trainer.npc)
                    .or_default()
                    .push(trainer);
            } else {
                unknown.push(trainer.npc);
            }
        }
        unknown
    }

    /// Supply an explicit item-ID mapping for a vendor. (R) Current NPC content records stock
    /// as prose; this mapping must come from a separately reviewed content source.
    pub fn set_vendor_stock_items(
        &mut self,
        npc_id: u64,
        item_ids: &[i32],
    ) -> Result<(), NpcInteractionError> {
        let npc = self
            .content
            .npcs
            .get(&npc_id)
            .ok_or(NpcInteractionError::UnknownNpc)?;
        if !has_role(npc, NpcRole::Vendor)
            || item_ids.len() > MAX_STORE_ITEMS
            || item_ids
                .iter()
                .any(|item_id| *item_id <= 0 || !self.content.prices.contains_key(item_id))
        {
            return Err(NpcInteractionError::InvalidOption);
        }
        let stock: BTreeSet<i32> = item_ids.iter().copied().collect();
        if stock.len() != item_ids.len() {
            return Err(NpcInteractionError::InvalidOption);
        }
        Arc::make_mut(&mut self.content)
            .vendor_items
            .insert(npc_id, stock);
        Ok(())
    }

    /// P-housing: the housing session reports whether the player is inside a lot; while true
    /// only the lot's own rows are in reach (`check_range`).
    pub fn set_in_house(&mut self, in_house: bool) {
        self.in_house = in_house;
    }

    /// Where the NPC stands in the continent. A lot NPC (`house_zone_id`) has no continent
    /// place: a quest pin or route to it must say "your house", not a world spot (P-housing).
    pub fn location(&self, npc_id: u64) -> Option<(u32, [f32; 3])> {
        let npc = self.content.npcs.get(&npc_id)?;
        if npc.house_zone_id.is_some() {
            return None;
        }
        Some((npc.zone_id.unwrap_or(OPEN_WORLD_ZONE), npc.position?))
    }

    pub(crate) fn close_visiting_menu(&mut self) {
        if self.active.as_ref().is_some_and(|a| Self::is_traveller(a.npc_id)) {
            self.active = None;
        }
    }

    /// (R) Five consecutive items from the town pool, advancing on each return. The
    /// immutable catalogue stays shared and stale menus cannot outlive the visit.
    pub(crate) fn merchant_visit(&mut self, id: u64, round: u64) {
        self.close_visiting_menu();
        let mut items = [0; 5];
        if let Some(stock) = self.content.vendor_items.get(&id).filter(|s| !s.is_empty()) {
            let start = (round % stock.len() as u64) as usize;
            for (slot, item) in items.iter_mut().zip(stock.iter().cycle().skip(start)) {
                *slot = *item;
            }
        }
        self.visit = Some((id, items));
    }

    pub(crate) fn is_traveller(id: u64) -> bool {
        MERCHANT_STOPS.iter().any(|stop| stop.0 == id)
    }

    fn absent_traveller(&self, id: u64) -> bool {
        self.visit.is_some_and(|(current, _)| current != id && Self::is_traveller(id))
    }

    fn on_display(&self, id: u64, item: i32) -> bool {
        // Filter before offering Shop, not just when encoding the merchant window.
        !crate::coin_shop::private_party_ticket(item)
            && self.visit.as_ref().is_none_or(|(current, items)| {
                !Self::is_traveller(id) || (*current == id && items.contains(&item))
            })
    }

    pub fn interact(
        &mut self,
        npc_id: u64,
        zone_id: u32,
        position: [f32; 3],
        quests: Option<&QuestEngine>,
    ) -> Result<InteractionMenu, NpcInteractionError> {
        self.interact_at(npc_id, None, zone_id, position, quests, None)
    }

    pub(crate) fn interact_at(
        &mut self,
        npc_id: u64,
        actor: Option<(u64, [f32; 3])>,
        zone_id: u32,
        position: [f32; 3],
        quests: Option<&QuestEngine>,
        shop: Option<&CoinShop>,
    ) -> Result<InteractionMenu, NpcInteractionError> {
        if self.absent_traveller(npc_id) {
            return Err(NpcInteractionError::UnknownNpc);
        }
        let npc = self
            .content
            .npcs
            .get(&npc_id)
            .ok_or(NpcInteractionError::UnknownNpc)?;
        let at = actor.map(|(_, at)| at).or(npc.position);
        check_range(npc, at, self.in_house, zone_id, position)?;
        let mut options = self.build_options(npc, quests)?;
        // Filter after assigning IDs so a season change cannot redirect a stale Shop click.
        if let Some(shop) = shop {
            options.retain(|option| {
                option.action != NpcAction::Shop
                    || self.merchant_items(npc_id, quests).any(|item| shop.sale_block(item.item_id).is_none())
            });
        }
        let packet = interaction_list_packet(npc, &options, &self.content)?;
        // Only an accepted click takes a following 26/6 back from a foreign prompt.
        self.foreign_click = false;
        self.active = Some(ActiveInteraction {
            npc_id,
            runtime_guid: actor.map(|(guid, _)| guid),
            position: at,
            options: options.clone(),
            shop_open: false,
            dialogue: None,
        });
        Ok(InteractionMenu {
            npc_id,
            options,
            packet,
        })
    }

    /// A hidden or rebound actor has no reach; never fall back to its old catalogue point.
    pub(crate) fn refresh_actor(&mut self, world: Option<&crate::world::NpcVisibility>) {
        if let Some(active) = &mut self.active
            && let Some(guid) = active.runtime_guid
        {
            active.position = world
                .and_then(|view| view.interaction_actor(guid))
                .filter(|(key, _)| *key == active.npc_id)
                .map(|(_, at)| at);
        }
    }

    /// Consume the exact client 26/10 body: u64 NPC GUID followed by i32 choice id.
    pub fn select(
        &mut self,
        packet: &[u8],
        zone_id: u32,
        position: [f32; 3],
        mut quests: Option<&mut QuestEngine>,
    ) -> Result<NpcSelection, NpcInteractionError> {
        if packet.len() != 16 || packet[..4] != [NPC_FAMILY as u8, 0, INTERACTION_SELECT as u8, 0] {
            return Err(NpcInteractionError::InvalidPacket);
        }
        let (Some(guid), Some(choice_id)) = (le::u64(packet, 4), le::i32(packet, 12)) else {
            return Err(NpcInteractionError::InvalidPacket);
        };
        let active = self.active.as_ref().ok_or(NpcInteractionError::NoInteraction)?;
        let npc_id = active.npc_id;
        if active.runtime_guid.unwrap_or(npc_id) != guid {
            return Err(NpcInteractionError::NoInteraction);
        }
        let npc = self
            .content
            .npcs
            .get(&npc_id)
            .ok_or(NpcInteractionError::UnknownNpc)?;
        check_range(npc, active.position, self.in_house, zone_id, position)?;
        let action = active
            .options
            .iter()
            .find(|option| option.id == choice_id)
            .ok_or(NpcInteractionError::InvalidOption)?
            .action
            .clone();

        match action {
            NpcAction::Talk => Ok(NpcSelection::Talk(self.dialogue_context(npc))),
            NpcAction::Shop => {
                let window = self.merchant_window(npc, quests.as_deref());
                if window.items.is_empty() {
                    return Err(NpcInteractionError::InvalidOption);
                }
                if let Some(active) = self.active.as_mut() {
                    active.shop_open = true;
                }
                Ok(NpcSelection::Shop(window))
            }
            NpcAction::Race => Ok(NpcSelection::Race),
            NpcAction::Derby => Ok(NpcSelection::Derby),
            NpcAction::Garage => Ok(NpcSelection::Garage),
            NpcAction::Soccer { game } => Ok(NpcSelection::Soccer(game)),
            NpcAction::CardDuel { activity } => Ok(NpcSelection::CardDuel(activity)),
            NpcAction::BuyCardPack { item_id, coins } => {
                Ok(NpcSelection::BuyCardPack { item_id, coins })
            }
            NpcAction::DigSite { game } => Ok(NpcSelection::DigSite(game)),
            NpcAction::Fish => Ok(NpcSelection::Fish),
            NpcAction::TowerDefense { game } => Ok(NpcSelection::TowerDefense(game)),
            NpcAction::Pirates { arena } => Ok(NpcSelection::Pirates(arena)),
            NpcAction::BoardGame { game } => Ok(NpcSelection::BoardGame(game)),
            NpcAction::Lobby { lobby_type } => Ok(NpcSelection::Lobby(lobby_type)),
            NpcAction::Challenge { id } => Ok(NpcSelection::Challenge(id)),
            NpcAction::Learn { profile } => {
                let trainer = self
                    .content
                    .job_trainers
                    .get(&npc_id)
                    .and_then(|list| list.iter().find(|t| t.profile == profile))
                    .cloned()
                    .ok_or(NpcInteractionError::InvalidOption)?;
                Ok(NpcSelection::Learn(trainer))
            }
            NpcAction::TurnInQuest { quest_id } => {
                let engine = quests
                    .as_deref_mut()
                    .ok_or(NpcInteractionError::NeedsQuestEngine)?;
                let turnin = engine.begin_turnin(quest_id, npc_id);
                // The menu lists every active quest this person takes back. Before its goals are
                // done (the last is often this very talk), its row talks instead of staying silent.
                if turnin.denial == Some(QuestDenial::Incomplete) {
                    return Ok(NpcSelection::Talk(self.dialogue_context(npc)));
                }
                Ok(NpcSelection::Quest(turnin))
            }
        }
    }

    /// Route Coin Store requests. Buys, sells and buy-backs (165/4, 5, 12) need the open shop and
    /// range, except a buy or sell from the gamedock Coin Shop window; the rest (165/2 definitions,
    /// 165/8 list, 165/14 gift) are session-free and stateless.
    ///
    /// A rejected sell (165/5) is answered with a client-readable 165/6 failure completion
    /// instead of an error, so the native window is told the sale did not happen (W148). A rejected
    /// buy-back gets a 165/13 failure the same way (W172, R). A valid 165/4 buy needs its own
    /// 165/6 failure: the native coin window does not send a second request through 66/43.
    pub fn handle_coin_store(
        &mut self,
        shop: &mut CoinShop,
        packet: &[u8],
        zone_id: u32,
        position: [f32; 3],
    ) -> Result<CoinShopOutcome, NpcInteractionError> {
        let is = |subtype: u16| packet.starts_with(&[COIN_STORE_FAMILY as u8, 0, subtype as u8, 0]);
        let (is_sell, is_buy_back) = (is(COIN_STORE_SELL), is_coin_store_buy_back(packet));
        // 2 definitions, 8 list update and 14 gift need no session; anything else (including an
        // unknown subtype) must pass the checks, which refuse what they do not know.
        // C1 (rc-0137): the gamedock Coin Shop window buys too. Lua `CoinStoreScreen.BuyItem`
        // (`00bffe30`) -> `BuyItemByItemId` (`00c77a30`) sends 165/4 with the session merchant
        // GUID (`01beea08`, never stored, so 0) and no window record (-1). No NPC shop is open for
        // it, so it skips the vendor checks for a row the window lists (`window_lists`; the client
        // sends this only for a row in its own coin store table, `00c77230`). The shop's own buy
        // still refuses a row that is not on sale, out of season or out of stock. Anything else
        // shaped like it takes the vendor checks and is refused there.
        let buy = is(COIN_STORE_BUY) && packet.len() == 28;
        let window_item = le::i32(packet, 16).filter(|&item| {
            buy && le::u64(packet, 4) == Some(0)
                && le::u32(packet, 12) == Some(u32::MAX)
                && shop.window_lists(item)
        });
        // The same window's Sell page names no merchant either (`00c77030`), and no NPC shop need be
        // open for it. The price does not depend on the merchant, and the shop's own sale still
        // checks that the item is owned, free, not worn and sellable.
        let window_sale = is_sell && packet.len() == 20 && le::u64(packet, 4) == Some(0);
        let session_free =
            window_item.is_some() || window_sale || [2, 8, 14].into_iter().any(is);
        let result = (if window_item.is_some_and(|item| shop.window_buy_disabled(item)) {
            Err(NpcInteractionError::InvalidOption)
        } else if session_free {
            Ok(())
        } else {
            self.check_coin_store(packet, zone_id, position)
        })
        .and_then(|()| {
            shop.handle(packet)
                .map_err(|error| NpcInteractionError::CoinShop(error.kind()))
        });
        match result {
            Err(error) if buy && !matches!(error, NpcInteractionError::CoinShop(_)) => {
                let code = if error == NpcInteractionError::InvalidOption {
                    crate::coin_shop::RESULT_INVALID_ITEM
                } else {
                    RESULT_INVALID_MERCHANT
                };
                shop.refuse_coin_buy(packet, code)
                    .map_err(|error| NpcInteractionError::CoinShop(error.kind()))
            }
            Err(error) if is_sell => Ok(shop.refuse_sell(packet, sell_refusal_code(&error))),
            Err(error) if is_buy_back => {
                Ok(shop.refuse_buy_back(packet, sell_refusal_code(&error)))
            }
            other => other,
        }
    }

    /// Session, range, length and merchant checks shared by Coin Store buys, sells and buy-backs.
    pub(crate) fn check_coin_store(
        &self,
        packet: &[u8],
        zone_id: u32,
        position: [f32; 3],
    ) -> Result<(), NpcInteractionError> {
        let active = self
            .active
            .as_ref()
            .ok_or(NpcInteractionError::NoOpenShop)?;
        if !active.shop_open {
            return Err(NpcInteractionError::NoOpenShop);
        }
        let npc = self
            .content
            .npcs
            .get(&active.npc_id)
            .ok_or(NpcInteractionError::UnknownNpc)?;
        check_range(npc, active.position, self.in_house, zone_id, position)?;
        let subtype = match (le::u16(packet, 0), le::u16(packet, 2)) {
            (Some(COIN_STORE_FAMILY), Some(subtype)) => subtype,
            _ => return Err(NpcInteractionError::InvalidPacket),
        };
        let expected_len = match subtype {
            COIN_STORE_BUY => 28,
            COIN_STORE_SELL => 20,
            COIN_STORE_BUY_BACK => 12,
            _ => return Err(NpcInteractionError::InvalidPacket),
        };
        if packet.len() != expected_len {
            return Err(NpcInteractionError::InvalidPacket);
        }
        // A buy-back names a sale transaction, not a merchant (client sender `00c76600`): the open
        // shop and range checks above are its whole authorization (R).
        if subtype == COIN_STORE_BUY_BACK {
            return Ok(());
        }
        let merchant_id = le::u64(packet, 4).ok_or(NpcInteractionError::InvalidPacket)?;
        // (R) Content NPC keys are used as the Coin Store merchant ID until an original binding
        // between runtime actor GUIDs and merchant IDs is recovered.
        // Recovered (W148): the NpcMerchantV2 window sells through `00c77030`, which sends the
        // session merchant GUID globals `01beea08`/`01beea0c`; no store to them exists in the
        // client's code, so they stay the null GUID. The legacy window's data source also starts
        // at the null pair (ctor `00cfef39`, reader `00cf16c0`). A native sell therefore names no
        // merchant (0). The server's own open-shop session is the authority, so a null merchant
        // means "the shop this player has open" (R); any other value must match that shop.
        let null_sell = subtype == COIN_STORE_SELL && merchant_id == 0;
        if merchant_id != active.npc_id && !null_sell {
            return Err(NpcInteractionError::WrongMerchant);
        }
        if subtype == COIN_STORE_BUY {
            let item_id = le::i32(packet, 16).ok_or(NpcInteractionError::InvalidPacket)?;
            if !self
                .content
                .vendor_items
                .get(&active.npc_id)
                .is_some_and(|stock| stock.contains(&item_id))
                || !self.on_display(active.npc_id, item_id)
            {
                return Err(NpcInteractionError::InvalidOption);
            }
        }
        Ok(())
    }

    /// Parse an in-game 66/43 buy request for an open vendor session.
    ///
    /// (R) Requiring an active shop is this server's session gate. The client field meanings and
    /// transaction rules are unresolved, so this only parses the request; it changes no balance.
    pub fn handle_merchant_request_66_43(
        &self,
        packet: &[u8],
    ) -> Result<MerchantBuyRequestV2, NpcInteractionError> {
        if !self.active.as_ref().is_some_and(|active| active.shop_open) {
            return Err(NpcInteractionError::NoOpenShop);
        }
        decode_merchant_buy_66_43(packet)
    }

    /// (R) Enforce reconstructed stock, active-shop and proximity policy for a 66/43 buy.
    pub fn validate_merchant_item_66_43(
        &self,
        item_id: i32,
        zone_id: u32,
        position: [f32; 3],
    ) -> Result<(), NpcInteractionError> {
        let active = self
            .active
            .as_ref()
            .ok_or(NpcInteractionError::NoOpenShop)?;
        if !active.shop_open {
            return Err(NpcInteractionError::NoOpenShop);
        }
        if !self
            .content
            .vendor_items
            .get(&active.npc_id)
            .is_some_and(|stock| stock.contains(&item_id))
            || !self.on_display(active.npc_id, item_id)
        {
            return Err(NpcInteractionError::InvalidOption);
        }
        let npc = self
            .content
            .npcs
            .get(&active.npc_id)
            .ok_or(NpcInteractionError::UnknownNpc)?;
        check_range(npc, active.position, self.in_house, zone_id, position)
    }

    /// Return the native 66/46 hide message and clear this session's active merchant.
    pub fn close(&mut self, npc_id: u64) -> Result<Vec<u8>, NpcInteractionError> {
        let active = self
            .active
            .as_ref()
            .ok_or(NpcInteractionError::NoInteraction)?;
        if active.npc_id != npc_id {
            return Err(NpcInteractionError::NoInteraction);
        }
        if !active.shop_open {
            return Err(NpcInteractionError::NoOpenShop);
        }
        // (R) Clear server session state when the exact native 66/46 hide packet is sent.
        self.active = None;
        let mut packet = MERCHANT_FAMILY.to_le_bytes().to_vec();
        packet.extend(MERCHANT_HIDE.to_le_bytes());
        Ok(packet)
    }

    /// Clear a client-closed conversation while preserving an open vendor session.
    pub fn close_dialogue(&mut self) {
        if self.active.as_ref().is_some_and(|active| !active.shop_open) {
            self.active = None;
        }
    }

    /// Whether `npc_id` is still this session's active NPC and the player stands in its reach.
    /// The 26/10 start gate checks range once; a later 26/6 answer (T543 quest conversation)
    /// repeats it so a player who walked or teleported away cannot keep answering.
    pub fn in_reach_of_active(&self, npc_id: u64, zone_id: u32, position: [f32; 3]) -> bool {
        self.active.as_ref().is_some_and(|active| {
            active.npc_id == npc_id && self.content.npcs.get(&npc_id).is_some_and(|npc| {
                check_range(npc, active.position, self.in_house, zone_id, position).is_ok()
            })
        })
    }

    /// Whether the player stands in reach of content NPC `npc_id` (the 26/8 range rule).
    pub fn in_reach(&self, npc_id: u64, zone_id: u32, position: [f32; 3]) -> bool {
        !self.absent_traveller(npc_id)
            && self.content.npcs.get(&npc_id).is_some_and(|npc| {
                check_range(npc, npc.position, self.in_house, zone_id, position).is_ok()
            })
    }

    /// (R) T773: remember the 26/3 a Talk actually sent: its exact rows and the page body
    /// behind each explainer row. A later Talk replaces them and closing the interaction
    /// clears them, so a 26/6 can only replay what the client was shown.
    pub(crate) fn record_dialogue(
        &mut self,
        runtime_guid: u64,
        rows: Vec<[u32; 5]>,
        pages: Vec<ExplainTopic>,
    ) {
        if let Some(active) = self.active.as_mut() {
            active.dialogue = Some(OpenDialogue {
                runtime_guid,
                rows,
                pages,
                close_echo_expected: false,
            });
        }
    }

    pub(crate) fn dialogue_has_row(&self, actor: u64, row: [u32; 5]) -> bool {
        self.active.as_ref()
            .and_then(|active| active.dialogue.as_ref())
            .is_some_and(|dialogue| dialogue.runtime_guid == actor && dialogue.rows.contains(&row))
    }

    /// (R) T773: the page for one explainer response id on the open dialogue, with the
    /// exact rows the client was shown. Read-only: the id must be one this dialogue sent,
    /// so a hostile 26/6 can only re-read an offered locale text, never a page, item or
    /// effect of its choosing. Replaying the stored rows keeps the dialog's quest row and
    /// its old labels stable even if the content reloads. T844: the caller re-shows the
    /// page by closing the dialog first, so choosing the page also marks the close the
    /// client will echo, here, where the page that earns that close is chosen.
    pub(crate) fn explainer_page(&mut self, response_id: i32) -> Option<DialoguePage> {
        let active = self.active.as_mut()?;
        let dialogue = active.dialogue.as_mut()?;
        let body_string_id = dialogue
            .pages
            .iter()
            .find(|topic| topic.response_id == response_id)?
            .body_string_id;
        dialogue.close_echo_expected = true;
        Some(DialoguePage {
            content_key: active.npc_id,
            runtime_guid: dialogue.runtime_guid,
            body_string_id,
            rows: dialogue.rows.clone(),
        })
    }

    /// T538: the last 26/8 targeted a runtime actor this router does not own (an event actor
    /// such as the Voting Box). A 26/6 that follows belongs to that route, not to a
    /// dialogue here, so the fallback close must not answer it. Opening a new menu clears it.
    pub(crate) fn set_foreign_click(&mut self, foreign: bool) {
        self.foreign_click = foreign;
    }

    /// A one-line, Exit-only dialogue takes ownership of 26/6 without opening a menu.
    pub(crate) fn open_direct_dialogue(&mut self) {
        self.foreign_click = false;
        self.active = None;
    }

    /// T538: whether the last 26/8 targeted an actor this router does not own.
    pub(crate) fn foreign_click(&self) -> bool {
        self.foreign_click
    }

    /// (R) T844: consume the client's echo of the dialog close the server sent to re-show
    /// a greeter page. The reliable channel delivers that echo before the re-shown dialog
    /// can send another 26/6, so the first close after a page is the echo and the next one
    /// is the player leaving. A close with no page replay pending is never swallowed.
    pub(crate) fn take_dialog_close_echo(&mut self) -> bool {
        self.active
            .as_mut()
            .and_then(|active| active.dialogue.as_mut())
            .is_some_and(|dialogue| std::mem::take(&mut dialogue.close_echo_expected))
    }

    /// End the offered menu once its choice committed. Refused choices keep it
    /// open so the player can pick another option from the same list.
    pub fn consume_active(&mut self) {
        self.active = None;
    }

    pub fn quest_title_string_id(&self, npc_id: u64, quest_id: u32) -> Option<u32> {
        let npc = self.content.npcs.get(&npc_id)?;
        npc.quests_given
            .iter()
            .chain(&npc.quests_accepted)
            .find(|entry| entry.quest_id == Some(quest_id))
            .and_then(|entry| entry.title_string_id)
    }

    /// Candidate for the reconstructed Talk-to-offer policy (R). The client
    /// proves a generic 26/9 option list, not which server choice starts 49/1.
    pub fn offerable_quest_for_talk(&self, npc_id: u64, quests: &QuestEngine) -> Option<u32> {
        self.offerable_quest_for_talk_as(npc_id, quests, None)
    }

    /// As [`Self::offerable_quest_for_talk`], for a player in `active_job`: a giver of several
    /// jobs' quests offers the active job's first (Cleetus' Brawler and Miner starters), then a
    /// quest of another learned job, which accepting switches into (R).
    pub fn offerable_quest_for_talk_as(
        &self,
        npc_id: u64,
        quests: &QuestEngine,
        active_job: Option<i32>,
    ) -> Option<u32> {
        let candidates = self.quest_candidates(npc_id, quests);
        let in_job = |id: u32| {
            active_job.is_none_or(|active| {
                quests
                    .required_profile(id)
                    .is_none_or(|job| job == active)
            })
        };
        // QF: a quest never done comes before a repeatable quest's next run, so a daily quest
        // does not hide its giver's new ones; then the active job's quests first.
        let rank = |id: u32| (quests.state().is_done(id), !in_job(id));
        (candidates.into_iter())
            .filter(|id| quests.can_offer(*id, npc_id))
            .min_by_key(|id| rank(*id))
    }

    /// The quests a Talk with this giver may offer, in the order it tries them: the NPC row's
    /// `quest_ids_given`, then the catalogue's quests naming it as giver, each once. Empty for an
    /// NPC without the quest-giver role.
    pub fn quest_candidates(&self, npc_id: u64, quests: &QuestEngine) -> Vec<u32> {
        let Some(npc) = self.content.npcs.get(&npc_id) else {
            return Vec::new();
        };
        if !has_role(npc, NpcRole::QuestGiver) {
            return Vec::new();
        }
        let mut seen = BTreeSet::new();
        let mut ids = npc.quest_ids_given.clone();
        ids.extend(quests.quest_ids_for_giver(npc_id));
        ids.retain(|quest_id| seen.insert(*quest_id));
        ids
    }

    /// Reconstructed target association (R): same-zone NPC notes mark a quest title as a target.
    pub fn named_target_quest_for_talk(&self, npc_id: u64, quests: &QuestEngine) -> Option<u32> {
        let target = self.content.npcs.get(&npc_id)?;
        let zone_id = target.zone_id?;
        for giver in self
            .content
            .npcs
            .values()
            .filter(|giver| giver.zone_id == Some(zone_id))
        {
            for binding in &giver.quests_given {
                let Some(quest_id) = binding.quest_id else {
                    continue;
                };
                if !quests
                    .quest_ids_for_giver(giver.npc_id)
                    .any(|bound| bound == quest_id)
                    || !quests
                        .progress(quest_id)
                        .is_some_and(|progress| progress.status == QuestStatus::Active)
                {
                    continue;
                }
                let Some(title) = binding
                    .title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                else {
                    continue;
                };
                let marker = format!("{} (target", title.trim().to_lowercase());
                if target
                    .quests_given_text
                    .iter()
                    .any(|line| line.to_lowercase().contains(&marker))
                {
                    return Some(quest_id);
                }
            }
        }
        None
    }

    fn build_options(
        &self,
        npc: &NpcRecord,
        quests: Option<&QuestEngine>,
    ) -> Result<Vec<InteractionOption>, NpcInteractionError> {
        // (R) New offers are returned after Talk; the native client only proves that
        // 26/9 carries generic actions and that 49/1 opens a separate quest screen.
        let mut options = vec![(NpcAction::Talk, TALK_STRING_ID)];
        if let Some(engine) = quests {
            let mut seen = BTreeSet::new();
            for quest_id in npc
                .quests_accepted
                .iter()
                .filter_map(|entry| entry.quest_id)
            {
                if !seen.insert(quest_id)
                    || engine
                        .progress(quest_id)
                        .is_none_or(|progress| progress.status != QuestStatus::Active)
                {
                    continue;
                }
                options.push((
                    NpcAction::TurnInQuest { quest_id },
                    self.quest_title_string_id(npc.npc_id, quest_id)
                        .unwrap_or(0),
                ));
            }
        }
        // (R) The content `vendor` role opens the stock window; the explicit `vendors.json`
        // mapping authorizes which priced items it may show or sell (`load` refuses a mapping
        // for a role-less NPC). A shop row needs a `stores.json` purchase price: the 165/10
        // list is built from priced rows only (`coin_merchant_packets`), so a role-bearing NPC
        // with no priced stock has no window to open. T774: it used to offer Shop and the client
        // opened an empty merchant window (native 2026-10-26, Mr. Twinkle).
        if has_role(npc, NpcRole::Vendor) && self.merchant_items(npc.npc_id, quests).next().is_some() {
            options.push((NpcAction::Shop, SHOP_STRING_ID));
        }
        if self.content.race_gates.contains(&npc.npc_id) {
            options.push((NpcAction::Race, self.content.race_string_id));
        }
        if self.content.derby_gates.contains(&npc.npc_id) {
            options.push((NpcAction::Derby, self.content.derby_string_id));
            let lobby = self.content.derby_lobby;
            options.extend(lobby.map(|(lobby_type, name)| (NpcAction::Lobby { lobby_type }, name)));
        }
        if self.content.garage_gates.contains(&npc.npc_id) {
            options.push((NpcAction::Garage, self.content.garage_string_id));
        }
        if self.content.soccer_gates.contains(&npc.npc_id) {
            // (R) A gate's radial is its rows alone (`jCjxTaJfPt0_34.00`, 2010).
            options.retain(|(action, _)| !matches!(action, NpcAction::Talk));
            let rows = self.content.soccer_rows.iter();
            options.extend(rows.map(|&(game, name)| (NpcAction::Soccer { game }, name)));
            // Global.Text 3212 is the lobby, not Snowhill's solo/quest match (37945).
            options.push((NpcAction::Lobby { lobby_type: crate::soccer_entry::SOCCER_LOBBY }, 3212));
        }
        // (R) A deck's row shows while the player's quest asks for that duel: Sam offered hers on
        // Practice Makes Perfect (sheet `iud_NyVa_2o_3884.00`); a lone row opens it directly.
        if let (Some(decks), Some(engine)) = (self.content.card_duels.get(&npc.npc_id), quests) {
            let wanted = decks.iter().filter(|deck| engine.wants_minigame(deck.2));
            options.extend(wanted.map(|&(activity, name, _)| (NpcAction::CardDuel { activity }, name)));
        }
        if let Some(packs) = self.content.card_packs.get(&npc.npc_id) {
            options.extend(
                packs.iter().map(|&(item_id, name, coins)| (NpcAction::BuyCardPack { item_id, coins }, name)),
            );
        }
        // (R) Likewise a dig: its row shows once the quest has reached the game step.
        if let (Some(&(game, name)), Some(engine)) = (self.content.dig_sites.get(&npc.npc_id), quests) {
            if engine.wants_minigame(game) {
                options.push((NpcAction::DigSite { game }, name));
            }
        }
        if self.content.fish_gates.contains(&npc.npc_id) {
            options.push((NpcAction::Fish, self.content.fish_string_id));
        }
        if let Some(table) = self.content.tower_defense_tables.get(&npc.npc_id) {
            // (R) A table has nobody to talk to: "click on it and select <game>" (wiki).
            options.retain(|(action, _)| !matches!(action, NpcAction::Talk));
            let rows = (table.games.iter())
                .map(|&(game, name)| (NpcAction::TowerDefense { game }, name));
            options.extend(rows);
        }
        if let Some(stand) = self.content.pirates_stands.get(&npc.npc_id) {
            // (R) "Click this bookstand to register yer ship" (427889): a stand is only a way in.
            options.retain(|(action, _)| !matches!(action, NpcAction::Talk));
            options.extend(stand.games.iter().map(|&(arena, name)| (NpcAction::Pirates { arena }, name)));
        }
        if let Some(table) = self.content.board_tables.get(&npc.npc_id) {
            // (R) A table has nobody to talk to, as for Tower Defense's.
            options.retain(|(action, _)| !matches!(action, NpcAction::Talk));
            options.extend(table.games.iter().map(|&(game, name)| (NpcAction::BoardGame { game }, name)));
            options.extend(table.lobbies.iter().map(|&(lobby_type, name)| (NpcAction::Lobby { lobby_type }, name)));
        }
        for &(id, label) in self
            .content
            .challenge_gates
            .get(&npc.npc_id)
            .into_iter()
            .flatten()
        {
            if crate::world_challenge::bucket_quest(id).is_some() {
                options.retain(|(action, _)| !matches!(action, NpcAction::Talk));
                if !crate::world_challenge::bucket_unlocked(id, quests) {
                    continue;
                }
            }
            if matches!(id, crate::world_challenge::FLU_SEASON | crate::world_challenge::MASTERLESS_NINJA)
                && !quests.is_some_and(|engine| engine.wants_minigame(id))
            {
                continue;
            }
            if !crate::world_challenge::snowball_round(id)
                || quests.is_some_and(|engine| engine.wants_minigame(id))
            {
                options.push((NpcAction::Challenge { id }, label));
            }
        }
        for trainer in self
            .content
            .job_trainers
            .get(&npc.npc_id)
            .into_iter()
            .flatten()
        {
            options.push((
                NpcAction::Learn {
                    profile: trainer.profile,
                },
                trainer.label_string_id,
            ));
        }
        if options.len() > MAX_MENU_OPTIONS {
            return Err(NpcInteractionError::InvalidOption);
        }
        Ok(options
            .into_iter()
            .enumerate()
            .map(|(index, (action, string_id))| InteractionOption {
                // (R) The native menu proves choice 1 for Talk; subsequent choice IDs are local.
                id: index as i32 + 1,
                action,
                string_id,
            })
            // Keep the old IDs: a stale Talk selection must not start a challenge.
            .filter(|option| !npc.challenge_prop || !matches!(option.action, NpcAction::Talk))
            // Filter after assigning IDs: replaying an old selection at a multi-job
            // trainer must never select the next lesson instead.
            .filter(|option| !matches!(
                option.action,
                NpcAction::Learn { profile } if quests.is_some_and(|q| q.knows_profile(profile))
            ))
            .collect())
    }

    /// This person's next line of `townsfolk_lines.json`, for a talk with nothing else to say.
    /// The lines take turns from visit to visit; a new login starts at the first again.
    pub fn next_idle_line(&mut self, npc_id: u64) -> Option<u32> {
        let lines = self.content.idle_lines.get(&npc_id)?;
        let said = self.idle_said.entry(npc_id).or_default();
        let line = lines.get(*said % lines.len().max(1)).copied();
        *said = said.wrapping_add(1);
        line
    }

    fn dialogue_context(&self, npc: &NpcRecord) -> DialogueContext {
        // (R) Prefer the first UCDT name ID; the native ShowDialog payload is not serialized here.
        let mut title_ids: Vec<u32> = npc
            .quests_given
            .iter()
            .filter_map(|quest| quest.title_string_id)
            .collect();
        title_ids.sort_unstable();
        title_ids.dedup();
        DialogueContext {
            // The native ShowDialog field is a dialogue body, not an NPC-name field.
            // NPCs without a recovered greeting stay empty.
            body_string_id: npc.greeting_string_id,
            quest_title_string_ids: title_ids,
            explainer_topics: npc
                .explainer_topics
                .iter()
                .take(MAX_EXPLAIN_TOPICS)
                .enumerate()
                .map(|(index, topic)| ExplainTopic {
                    response_id: EXPLAIN_CHOICE_RESPONSE_BASE + index as i32,
                    label_string_id: topic.label_string_id,
                    body_string_id: topic.body_string_id,
                })
                .collect(),
        }
    }

    // The menu only needs the first eligible item. Build the full list on selection.
    fn merchant_items<'a>(
        &'a self,
        npc_id: u64,
        quests: Option<&'a QuestEngine>,
    ) -> impl Iterator<Item = MerchantItem> + 'a {
        self.content
            .vendor_items
            .get(&npc_id)
            .into_iter()
            .flatten()
            .filter(move |&&item| self.on_display(npc_id, item))
            .filter(move |&&item| crate::coin_shop::quest_stock_available(item, quests))
            .filter_map(|item_id| {
                let price = self.content.prices.get(item_id)?;
                Some(MerchantItem {
                    item_id: price.item_id,
                    purchase_price_coins: Some(price.purchase_price_coins?),
                    tint_group_id: price.tint_group_id.unwrap_or(0),
                })
            })
    }

    fn merchant_window(&self, npc: &NpcRecord, quests: Option<&QuestEngine>) -> MerchantWindow {
        let mut items: Vec<_> = self.merchant_items(npc.npc_id, quests).collect();
        if npc.vendor_descending_ids {
            items.reverse();
        }
        MerchantWindow {
            npc_id: npc.npc_id,
            stock_description: npc.vendor_stock.clone(),
            items,
        }
    }
}

#[cfg(test)]
#[test]
fn traveller_has_one_location_and_rejects_stale_stock() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let mut menu = NpcInteraction::load(&root.join("npcs"), &root.join("stores.json"))?;
    let mut view = crate::world::NpcVisibility::load(&root)?;
    for (id, _, _) in MERCHANT_STOPS {
        view.merchant_visit(id);
        menu.merchant_visit(id, 0);
        for (other, _, _) in MERCHANT_STOPS {
            let pos = menu.location(other).ok_or("missing merchant stop")?.1;
            assert_eq!(view.actor_position(other).is_some(), id == other);
            assert_eq!(menu.in_reach(other, 0, pos), id == other);
            assert_eq!(menu.interact(other, 0, pos, None).is_ok(), id == other);
        }
        let first = menu.merchant_window(&menu.content.npcs[&id], None);
        assert_eq!(first.items.len(), 5);
        menu.merchant_visit(id, 1);
        assert!(menu.active.is_none());
        assert!(!menu.on_display(id, first.items[0].item_id));
        let next = menu.merchant_window(&menu.content.npcs[&id], None);
        assert_eq!(next.items.len(), 5);
        assert_eq!(next.items[0].item_id, first.items[1].item_id);
    }
    Ok(())
}

/// F803: the 165/12 skip in `gameplay/npc.rs` now uses the Coin Store route's own predicate, so a
/// moved subtype or a new 165/x packet is decided in one place. The client request writer is
/// `00c759c0` and the sender `00c76600`; the 12-byte body is the sale transaction id and one
/// context dword.
#[cfg(test)]
#[test]
fn the_buy_back_predicate_matches_only_the_165_12_header() {
    let request = [165, 0, 12, 0, 7, 0, 0, 0, 0, 0, 0, 0];
    assert!(is_coin_store_buy_back(&request));
    for other in [
        &[165, 0, 4, 0][..],
        &[165, 0, 5, 0][..],
        &[165, 0, 13, 0][..],
        &[66, 0, 43, 0][..],
        &[165, 0, 12][..],
        &[][..],
    ] {
        assert!(
            !is_coin_store_buy_back(other),
            "a non-buy-back header must not skip the collect event: {other:?}"
        );
    }
}

/// (R) The Coin Store 165/12 buy-back header. The client's request writer is `00c759c0` and the
/// sender `00c76600`; the 12-byte layout is checked by `check_coin_store`.
pub(crate) fn is_coin_store_buy_back(packet: &[u8]) -> bool {
    packet.starts_with(&[COIN_STORE_FAMILY as u8, 0, COIN_STORE_BUY_BACK as u8, 0])
}

fn has_role(npc: &NpcRecord, role: NpcRole) -> bool {
    let name = match role {
        NpcRole::Vendor => "vendor",
        NpcRole::QuestGiver => "quest_giver",
        NpcRole::Ambient => "ambient",
    };
    npc.roles.iter().any(|value| value == name)
}

/// Result code a refused sell reports to the client (R mapping onto the client's result names).
fn sell_refusal_code(error: &NpcInteractionError) -> u32 {
    match error {
        NpcInteractionError::InvalidPacket => RESULT_FAILURE,
        NpcInteractionError::CoinShop(_) => RESULT_SERVICE_UNAVAILABLE,
        _ => RESULT_INVALID_MERCHANT,
    }
}

fn check_range(
    npc: &NpcRecord,
    at: Option<[f32; 3]>,
    in_house: bool,
    zone_id: u32,
    position: [f32; 3],
) -> Result<(), NpcInteractionError> {
    let npc_zone = npc.zone_id.unwrap_or(OPEN_WORLD_ZONE);
    let npc_position = at.ok_or(NpcInteractionError::MissingPosition)?;
    if position
        .iter()
        .chain(npc_position.iter())
        .any(|value| !value.is_finite())
    {
        return Err(NpcInteractionError::OutOfRange);
    }
    // A lot NPC answers only inside its lot's scene (P-housing); the continent never reaches it.
    if let Some(house) = npc.house_zone_id {
        if zone_id != house {
            return Err(NpcInteractionError::WrongZone);
        }
    } else if in_house {
        // Inside a lot only the lot's own NPCs answer: a continent row whose regional label
        // happens to equal the lot's zone id must not (house zone ids 1-34 and the labels 1-17
        // share one number space).
        return Err(NpcInteractionError::WrongZone);
    } else if zone_id != npc_zone && zone_id != OPEN_WORLD_ZONE {
        // (R) Regional `zone_id`s are content package labels inside the one
        // continent (local world zone 0); there the distance check decides reach.
        return Err(NpcInteractionError::WrongZone);
    }
    let distance_squared: f64 = position
        .iter()
        .zip(npc_position)
        .map(|(player, target)| {
            let delta = f64::from(*player) - f64::from(target);
            delta * delta
        })
        .sum();
    if distance_squared > INTERACTION_RADIUS * INTERACTION_RADIUS {
        return Err(NpcInteractionError::OutOfRange);
    }
    Ok(())
}

fn interaction_list_packet(
    npc: &NpcRecord,
    options: &[InteractionOption],
    content: &NpcContent,
) -> Result<Vec<u8>, NpcInteractionError> {
    if npc.name.len() > MAX_NAME_BYTES || options.len() > MAX_MENU_OPTIONS {
        return Err(NpcInteractionError::InvalidOption);
    }
    let mut packet = vec![NPC_FAMILY as u8, 0, INTERACTION_LIST as u8, 0];
    // (R) The region's reconstructed NPC key is used until the live actor GUID is supplied.
    packet.extend(npc.npc_id.to_le_bytes());
    // A lone action needs no wheel: with this byte set the client selects it at once
    // (`00a38570`, the popup's +0x18), as the original does (`-zp-94_-ImE` 388.00-388.50).
    packet.push(u8::from(options.len() == 1));
    packet.extend((options.len() as i32).to_le_bytes());
    for option in options {
        // 00a38570 passes word two to radialMenu:setButton as the image ID.
        let icon = content.menu_icons.as_ref().map_or(0, |icons| {
            icons.for_action(&option.action, content.derby_lobby)
        });
        for value in [option.id, icon, option.string_id as i32, 0, 0, 0, 0] {
            packet.extend(value.to_le_bytes());
        }
    }
    packet.extend((npc.name.len() as u32).to_le_bytes());
    packet.extend(npc.name.as_bytes());
    packet.extend([1, 0]);
    Ok(packet)
}

fn validate_npc(npc: &NpcRecord) -> io::Result<()> {
    if npc.npc_id == 0
        || npc.name.is_empty()
        || npc.name.len() > MAX_NAME_BYTES
        || npc.roles.is_empty()
        || npc
            .position
            .is_some_and(|position| position.iter().any(|value| !value.is_finite()))
        // A zero id would ask the client for no text and a longer list would not fit the
        // dialog's five buttons; both are content bugs, refused at load.
        || npc.explainer_topics.len() > MAX_EXPLAIN_TOPICS
        || npc
            .explainer_topics
            .iter()
            .any(|topic| topic.label_string_id == 0 || topic.body_string_id == 0)
    {
        let message = format!(
            "person {} ({}): it needs an npc_id, a short name, at least one role, a real position and complete topics",
            npc.npc_id, npc.name
        );
        return Err(io::Error::new(io::ErrorKind::InvalidData, message));
    }
    Ok(())
}

/// rc-0136 F4 vendors: the NPCs `content_dir`'s `vendors.json` stocks (a working shop), for the
/// world table's vendor marker; none without the file. The shop loader validates the rows.
pub fn stocked_vendor_ids(content_dir: &Path) -> io::Result<BTreeSet<u64>> {
    let path = content_dir.join("vendors.json");
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let file: VendorFile = serde_json::from_slice(&read_bounded(&path, MAX_VENDOR_FILE_BYTES)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let stocked = file.vendors.into_iter().filter(|vendor| !vendor.item_ids.is_empty());
    Ok(stocked.map(|vendor| vendor.npc_id).collect())
}

fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(invalid("content is not a bounded regular file"));
    }
    fs::read(path)
}

/// The client request parsed by family 26/subtype 8 (`008b6bc0`, sent by `0092efe0`).
/// The native bytes prove an eight-byte target value and one trailing boolean byte; target
/// meaning is still caller-supplied until a capture/client field trace names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NpcInteractRequest {
    pub target: u64,
    pub trailing_flag: bool,
}

pub fn decode_npc_interact_26_8(packet: &[u8]) -> Result<NpcInteractRequest, NpcInteractionError> {
    if packet.len() != 13 || packet[..4] != [26, 0, NPC_INTERACT as u8, 0] || packet[12] > 1 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    Ok(NpcInteractRequest {
        target: le::u64(packet, 4).ok_or(NpcInteractionError::InvalidPacket)?,
        trailing_flag: packet[12] == 1,
    })
}

impl NpcInteractRequest {
    pub fn encode(self) -> Vec<u8> {
        let mut packet = vec![26, 0, NPC_INTERACT as u8, 0];
        packet.extend(self.target.to_le_bytes());
        packet.push(u8::from(self.trailing_flag));
        packet
    }
}

/// Raw-but-typed field order from the ShowDialog reader `00a9ef10`.
/// Field names describe wire order only; no dialogue semantics are inferred here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DialoguePacket26_3 {
    pub initial_dwords: [u32; 4],
    pub initial_flag: bool,
    pub initial_float_bits: u32,
    pub choices: Vec<[u32; 5]>,
    pub choice_vectors: [[u32; 4]; 2],
    pub vector_flag: bool,
    pub final_vector: [u32; 4],
    pub float_after_vector_bits: u32,
    pub final_flags: [bool; 3],
    pub final_float_bits: u32,
    pub final_dword: u32,
}

/// Encode client family 26/subtype 3 using the exact field sequence read by `00a9ef10`.
pub fn encode_dialogue_26_3(message: &DialoguePacket26_3) -> Result<Vec<u8>, NpcInteractionError> {
    if message.choices.len() > 5 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut packet = Vec::with_capacity(93 + message.choices.len() * 20);
    packet.extend([26, 0, 3, 0]);
    put_words(&mut packet, &message.initial_dwords);
    packet.push(u8::from(message.initial_flag));
    packet.extend(message.initial_float_bits.to_le_bytes());
    put_words(&mut packet, &[message.choices.len() as u32]);
    for choice in &message.choices {
        put_words(&mut packet, choice);
    }
    for vector in message.choice_vectors {
        put_words(&mut packet, &vector);
    }
    packet.push(u8::from(message.vector_flag));
    put_words(&mut packet, &message.final_vector);
    packet.extend(message.float_after_vector_bits.to_le_bytes());
    for flag in message.final_flags {
        packet.push(u8::from(flag));
    }
    packet.extend(message.final_float_bits.to_le_bytes());
    packet.extend(message.final_dword.to_le_bytes());
    Ok(packet)
}

pub fn decode_dialogue_26_3(packet: &[u8]) -> Result<DialoguePacket26_3, NpcInteractionError> {
    if packet.len() < 93 || packet.len() > MAX_WIRE_PACKET_BYTES || packet[..4] != [26, 0, 3, 0] {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut cursor = WireCursor::new(&packet[4..]);
    let initial_dwords = cursor.words::<4>()?;
    let initial_flag = cursor.boolean()?;
    let initial_float_bits = cursor.u32()?;
    let count = cursor.u32()? as usize;
    if count > MAX_DIALOGUE_CHOICES || packet.len() != 93 + count * 20 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut choices = Vec::with_capacity(count);
    for _ in 0..count {
        choices.push(cursor.words::<5>()?);
    }
    let choice_vectors = [cursor.words::<4>()?, cursor.words::<4>()?];
    let vector_flag = cursor.boolean()?;
    let final_vector = cursor.words::<4>()?;
    let float_after_vector_bits = cursor.u32()?;
    let final_flags = [cursor.boolean()?, cursor.boolean()?, cursor.boolean()?];
    let final_float_bits = cursor.u32()?;
    let final_dword = cursor.u32()?;
    cursor.finish()?;
    Ok(DialoguePacket26_3 {
        initial_dwords,
        initial_flag,
        initial_float_bits,
        choices,
        choice_vectors,
        vector_flag,
        final_vector,
        float_after_vector_bits,
        final_flags,
        final_float_bits,
        final_dword,
    })
}

/// Client 26/6 dialogue response: one i32, the clicked row's stored id (the row's dword 1;
/// `009f6aa0` reads it from the dialog's `this+4+index` table and sends it). The quest row
/// was also captured as index 0, so the router accepts that form for it (R).
pub fn decode_dialogue_response_26_6(packet: &[u8]) -> Result<i32, NpcInteractionError> {
    if packet.len() != 8 || packet[..4] != [26, 0, 6, 0] {
        return Err(NpcInteractionError::InvalidPacket);
    }
    le::i32(packet, 4).ok_or(NpcInteractionError::InvalidPacket)
}

/// Server EndDialog command: native constructor `009f5760` has an empty body.
pub fn encode_dialogue_close_26_4() -> Vec<u8> {
    vec![26, 0, 4, 0]
}

/// Local conversation row based on the recovered Lua `AddResponseNode` tuple.
/// Native reader `00a9b480` reads five DWORDs; display resolves DWORD 3 as a
/// `Global.Text.<id>` locale key, then passes DWORDs 5 and 4 as background set
/// and image IDs. Lua `DialogTest` uses response background set 18. `300` and
/// `17` remain reconstructed response/opaque fields (R); image ID 0 means no
/// separate image, and locale row 8075 is "Goodbye".
pub fn dialogue_choice_row(response_id: i32, label_string_id: u32) -> [u32; 5] {
    [response_id as u32, 17, label_string_id, 0, 18]
}

/// (R) Response id for a dialog row that opens a quest offer.
pub const QUEST_CHOICE_RESPONSE: i32 = 301;

/// Dialog row that leads to a quest offer, labelled with the quest title.
pub fn quest_dialogue_choice(title_string_id: u32) -> [u32; 5] {
    dialogue_choice_row(QUEST_CHOICE_RESPONSE, title_string_id)
}

pub fn goodbye_dialogue_choice() -> [u32; 5] {
    dialogue_choice_row(GOODBYE_CHOICE_RESPONSE, GOODBYE_STRING_ID)
}

/// (R) Dialog row that opens one greeter explainer page (T773), labelled with its own
/// `Global.Text` id; the client echoes dword 1 in 26/6.
pub fn explainer_dialogue_choice(response_id: i32, label_string_id: u32) -> [u32; 5] {
    dialogue_choice_row(response_id, label_string_id)
}

/// The response rows one 26/3 carries: the quest row when the same Talk offers a quest,
/// then as many explainer pages as the five-button window leaves room for, then Goodbye.
/// Also returns the pages that got a row so the caller records exactly those.
pub(crate) fn dialogue_rows(
    context: &DialogueContext,
    quest_choice: Option<[u32; 5]>,
) -> (Vec<[u32; 5]>, Vec<ExplainTopic>) {
    let room = MAX_DIALOGUE_CHOICES.saturating_sub(1 + usize::from(quest_choice.is_some()));
    let pages: Vec<ExplainTopic> = context
        .explainer_topics
        .iter()
        .take(room)
        .cloned()
        .collect();
    let mut rows: Vec<[u32; 5]> = quest_choice.into_iter().collect();
    rows.extend(
        pages
            .iter()
            .map(|topic| explainer_dialogue_choice(topic.response_id, topic.label_string_id)),
    );
    rows.push(goodbye_dialogue_choice());
    (rows, pages)
}

/// Client quest accept/decline: native `QuestReply` stores quest id and bool.
/// Wire (captured natively, run 143124): u16 family 49 + u32 subtype 2, u32
/// quest id, u8 accept — 11 bytes, e.g. `31 00 02 00 00 00 d5 c6 2d 00 01`.
pub fn decode_quest_reply_49_2(packet: &[u8]) -> Result<(u32, bool), NpcInteractionError> {
    if packet.len() != 11 || packet[..6] != [49, 0, 2, 0, 0, 0] || packet[10] > 1 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let quest_id = le::u32(packet, 6).ok_or(NpcInteractionError::InvalidPacket)?;
    if quest_id == 0 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    Ok((quest_id, packet[10] == 1))
}

/// Client `QuestEndReplyPacket` (`00a864c0`, sender `00a97ef0`) is a native
/// six-byte family-49 header followed by the quest ID: 10 bytes total.
pub fn decode_quest_end_reply_49_14(packet: &[u8]) -> Result<u32, NpcInteractionError> {
    if packet.len() != 10 || packet[..6] != [49, 0, 14, 0, 0, 0] {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let quest_id = le::u32(packet, 6).ok_or(NpcInteractionError::InvalidPacket)?;
    (quest_id != 0)
        .then_some(quest_id)
        .ok_or(NpcInteractionError::InvalidPacket)
}

/// Fields decoded from quest family 49/subtype 1 (`00c7b7a0`). After the u16
/// family + u32 subtype header the first dword is the quest ID, followed by
/// five ShowQuestStartScreen fields: intro text, name, description, badge
/// image and profile icon (the meaning of the last two is still (R)).
/// Its first boolean is the client `membersOnly` argument. The reward bundle and
/// final fields retain their native order. The first trailing dword is forwarded
/// as Lua's `undeclinable` value; the second dword, float and two final booleans
/// have no resolved meaning.
///
/// Wire layout verified natively (Frida, run 142216): the client's
/// `ReadQuestPacketPrefix` (`00c7acd0`) reads u16 family + u32 subtype, then
/// `ReadFields` (`00c7b7a0`) reads six dwords (quest id + five screen fields), a
/// bool, the reward bundle, 8 bytes, a float and two bools — 114 bytes with an
/// empty bundle — and `00c7bb60` rejects any trailing bytes. An earlier layout
/// with an extra u16 prefix and a sixth screen field was 120 bytes and was
/// silently discarded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuestOfferPacket49_1 {
    pub quest_id: u32,
    pub intro_text_string_id: u32,
    /// Wire dword 2: not passed to Lua `ShowStartScreen` (native run 143124
    /// probe); meaning unresolved (R). Our builder sends the title id here.
    pub field_2: u32,
    /// Wire dword 3: Lua `name` (the quest card title). Probe-verified.
    pub name_string_id: u32,
    /// Wire dword 4: Lua `description` (shown under Show Details). Probe-verified.
    pub description_string_id: u32,
    /// Wire dword 5: not passed to Lua badge/icon/level; meaning unresolved (R).
    pub field_5: u32,
    pub members_only: bool,
    /// Serialized ClientRewardBundle body (69-byte empty base, followed by counted entries).
    pub reward_bundle_body: Vec<u8>,
    /// First dword is the client `undeclinable` argument; second remains unresolved.
    pub trailing_dwords: [u32; 2],
    pub trailing_float_bits: u32,
    pub trailing_flags: [bool; 2],
}

pub fn encode_quest_offer_49_1(
    message: &QuestOfferPacket49_1,
) -> Result<Vec<u8>, NpcInteractionError> {
    if !(69..=MAX_QUEST_BUNDLE_BYTES).contains(&message.reward_bundle_body.len()) {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut packet = Vec::with_capacity(6 + 4 + 20 + 1 + message.reward_bundle_body.len() + 14);
    packet.extend(QUEST_FAMILY.to_le_bytes());
    packet.extend(QUEST_OFFER.to_le_bytes());
    packet.extend(message.quest_id.to_le_bytes());
    put_words(
        &mut packet,
        &[
            message.intro_text_string_id,
            message.field_2,
            message.name_string_id,
            message.description_string_id,
            message.field_5,
        ],
    );
    packet.push(u8::from(message.members_only));
    packet.extend(&message.reward_bundle_body);
    put_words(&mut packet, &message.trailing_dwords);
    packet.extend(message.trailing_float_bits.to_le_bytes());
    for flag in message.trailing_flags {
        packet.push(u8::from(flag));
    }
    Ok(packet)
}

pub fn decode_quest_offer_49_1(packet: &[u8]) -> Result<QuestOfferPacket49_1, NpcInteractionError> {
    if packet.len() < 114
        || packet.len() > MAX_WIRE_PACKET_BYTES
        || packet[..6] != [49, 0, 1, 0, 0, 0]
    {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let reward_end = packet.len() - 14;
    let reward_start = 6 + 4 + 20 + 1;
    if reward_end - reward_start < 69 || reward_end - reward_start > MAX_QUEST_BUNDLE_BYTES {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut cursor = WireCursor::new(&packet[6..]);
    let quest_id = cursor.u32()?;
    let fields = cursor.words::<5>()?;
    let members_only = cursor.boolean()?;
    let reward_bundle_body = packet[reward_start..reward_end].to_vec();
    let mut tail = WireCursor::new(&packet[reward_end..]);
    let trailing_dwords = tail.words::<2>()?;
    let trailing_float_bits = tail.u32()?;
    let trailing_flags = [tail.boolean()?, tail.boolean()?];
    tail.finish()?;
    Ok(QuestOfferPacket49_1 {
        quest_id,
        intro_text_string_id: fields[0],
        field_2: fields[1],
        name_string_id: fields[2],
        description_string_id: fields[3],
        field_5: fields[4],
        members_only,
        reward_bundle_body,
        trailing_dwords,
        trailing_float_bits,
        trailing_flags,
    })
}

/// One merchant-list row as the client reads it (`00b29cd0`, 38 bytes on the wire).
///
/// The wire order is fixed. The 165/10 coin merchant record uses every field; the 66/42
/// Station Cash record uses `item_id` as the store bundle id and `quantity_available` as that
/// bundle's available count. `field_7` and `first_item_id` are not read by the recovered coin
/// column getter (`00cff140`); the SC data source names the latter `FirstItemId` (R).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantEntryV2 {
    /// Wire dword 1: item definition id (resolved through the client definition cache).
    pub item_id: u32,
    /// Wire dword 2: image-set (icon) id.
    pub icon_id: u32,
    /// Wire dword 3: tint value.
    pub tint_value: u32,
    /// Wire dword 4: name locale id.
    pub name_id: u32,
    /// Wire dword 5: description locale id.
    pub description_id: u32,
    /// Wire dword 6: quantity available (column 34). The server sends 0 for unlimited stock;
    /// how the client shows 0 was not captured (R).
    pub quantity_available: u32,
    /// Wire boolean 1: members-only row.
    pub members_only: bool,
    /// Wire dword 7: unread by the coin column getter. (R) meaning unresolved.
    pub field_7: u32,
    /// Wire dword 8: the SC store's `FirstItemId` position; 0 for a coin row. (R)
    pub first_item_id: u32,
    /// Wire dword 9: available tint group id (column 29).
    pub available_tint_group_id: u32,
    /// Wire boolean 2: the client may buy this row (column 31).
    pub can_buy: bool,
}

/// The nested merchant record: six wire dwords (`00b33020`) and the counted entries
/// (`00b2e620`).
///
/// `fields[0]` is the record scalar the client copies into a 165/4 buy as `merchant_unknown`
/// (`00cf10d0`); `fields[3]`/`fields[4]` are the merchant GUID low/high the client sends with
/// 165/4 buys and 165/5 sells (`00cf16c0`); `fields[1]`, `fields[2]` and `fields[5]` are not
/// read by the recovered path. `fields[6]` is not on the wire and must stay zero.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantGroupV2 {
    pub fields: [u32; 7],
    pub entries: Vec<MerchantEntryV2>,
}

/// 66/42 Station Cash merchant list (`00b48a10` case 42 -> `00b40a60` -> `00b3d5f0`).
///
/// The client passes `initial_dword` to `NpcMerchantV2:Show` as `timeLeft` and opens the
/// window in its Station Cash mode; -1 hides the timer. Coin vendors do not use this message
/// (see [`encode_coin_merchant_list_165_10`]): a 66/42 row is a store bundle id and count, not
/// a coin item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantListV2 {
    pub initial_dword: u32,
    pub group: MerchantGroupV2,
}

pub fn encode_merchant_list_66_42(
    message: &MerchantListV2,
) -> Result<Vec<u8>, NpcInteractionError> {
    if message.group.entries.len() > MAX_VENDOR_ITEMS || message.group.fields[6] != 0 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut packet = Vec::new();
    packet.extend([MERCHANT_FAMILY as u8, 0, MERCHANT_LIST as u8, 0]);
    put_words(&mut packet, &[message.initial_dword]);
    write_merchant_group(&mut packet, &message.group);
    if packet.len() > MAX_WIRE_PACKET_BYTES {
        return Err(NpcInteractionError::InvalidPacket);
    }
    Ok(packet)
}

pub fn decode_merchant_list_66_42(packet: &[u8]) -> Result<MerchantListV2, NpcInteractionError> {
    if packet.len() < 36
        || packet.len() > MAX_WIRE_PACKET_BYTES
        || packet[..4] != [MERCHANT_FAMILY as u8, 0, MERCHANT_LIST as u8, 0]
    {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut cursor = WireCursor::new(&packet[4..]);
    let initial_dword = cursor.u32()?;
    let group = read_merchant_group(&mut cursor)?;
    Ok(MerchantListV2 {
        initial_dword,
        group,
    })
}

/// 165/10 coin merchant list (`00c78fb0`): the record's rows fill the client's
/// `MerchantSellInventoryDataSource` and the handler raises `HandlerMerchant:Show("CoinStore")`
/// (`00c78c10`). The window displays those rows with coin prices; there is no time-left field
/// and no Station Cash header. The row layout is the shared `00b33020`/`00b29cd0` reader.
pub fn encode_coin_merchant_list_165_10(
    group: &MerchantGroupV2,
) -> Result<Vec<u8>, NpcInteractionError> {
    if group.entries.len() > MAX_VENDOR_ITEMS || group.fields[6] != 0 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut packet = Vec::new();
    packet.extend([
        COIN_STORE_FAMILY as u8,
        0,
        COIN_STORE_MERCHANT_LIST as u8,
        0,
    ]);
    write_merchant_group(&mut packet, group);
    if packet.len() > MAX_WIRE_PACKET_BYTES {
        return Err(NpcInteractionError::InvalidPacket);
    }
    Ok(packet)
}

pub fn decode_coin_merchant_list_165_10(
    packet: &[u8],
) -> Result<MerchantGroupV2, NpcInteractionError> {
    if packet.len() < 32
        || packet.len() > MAX_WIRE_PACKET_BYTES
        || packet[..4]
            != [
                COIN_STORE_FAMILY as u8,
                0,
                COIN_STORE_MERCHANT_LIST as u8,
                0,
            ]
    {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut cursor = WireCursor::new(&packet[4..]);
    read_merchant_group(&mut cursor)
}

fn write_merchant_group(out: &mut Vec<u8>, group: &MerchantGroupV2) {
    let [f0, f1, f2, f3, f4, f5, _] = group.fields;
    put_words(out, &[f0, f1, f2, f3, f4, f5]);
    put_words(out, &[group.entries.len() as u32]);
    for entry in &group.entries {
        put_words(
            out,
            &[
                entry.item_id,
                entry.icon_id,
                entry.tint_value,
                entry.name_id,
                entry.description_id,
                entry.quantity_available,
            ],
        );
        out.push(u8::from(entry.members_only));
        put_words(
            out,
            &[
                entry.field_7,
                entry.first_item_id,
                entry.available_tint_group_id,
            ],
        );
        out.push(u8::from(entry.can_buy));
    }
}

fn read_merchant_group(
    cursor: &mut WireCursor<'_>,
) -> Result<MerchantGroupV2, NpcInteractionError> {
    let [f0, f1, f2, f3, f4, f5] = cursor.words::<6>()?;
    let entry_count = cursor.u32()? as usize;
    if entry_count > MAX_VENDOR_ITEMS || entry_count > cursor.remaining() / 38 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        entries.push(MerchantEntryV2 {
            item_id: cursor.u32()?,
            icon_id: cursor.u32()?,
            tint_value: cursor.u32()?,
            name_id: cursor.u32()?,
            description_id: cursor.u32()?,
            quantity_available: cursor.u32()?,
            members_only: cursor.boolean()?,
            field_7: cursor.u32()?,
            first_item_id: cursor.u32()?,
            available_tint_group_id: cursor.u32()?,
            can_buy: cursor.boolean()?,
        });
    }
    cursor.finish()?;
    Ok(MerchantGroupV2 {
        fields: [f0, f1, f2, f3, f4, f5, 0],
        entries,
    })
}

/// Client 66/43 buy fields in serializer order (`00b3ab20`). `initial_dwords[0]`
/// is the Lua-selected item key, `trailing_dwords[0]` the quantity and
/// `trailing_dwords[2]` the generated request id (`00b43310`); mapping those to
/// our catalogue is reconstructed policy (R). The supplied client price is ignored.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MerchantBuyRequestV2 {
    pub initial_dwords: [u32; 2],
    pub context_dwords: [u32; 3],
    pub context_bytes: Vec<u8>,
    pub trailing_dwords: [u32; 3],
}

pub fn encode_merchant_buy_66_43(
    message: &MerchantBuyRequestV2,
) -> Result<Vec<u8>, NpcInteractionError> {
    if message.context_bytes.len() > MAX_MERCHANT_STRING_BYTES {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut packet = Vec::with_capacity(40 + message.context_bytes.len());
    packet.extend([66, 0, MERCHANT_BUY as u8, 0]);
    put_words(&mut packet, &message.initial_dwords);
    put_words(&mut packet, &message.context_dwords);
    put_words(&mut packet, &[message.context_bytes.len() as u32]);
    packet.extend(&message.context_bytes);
    put_words(&mut packet, &message.trailing_dwords);
    Ok(packet)
}

pub fn decode_merchant_buy_66_43(
    packet: &[u8],
) -> Result<MerchantBuyRequestV2, NpcInteractionError> {
    if packet.len() < 40
        || packet.len() > MAX_WIRE_PACKET_BYTES
        || packet[..4] != [66, 0, MERCHANT_BUY as u8, 0]
    {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let mut cursor = WireCursor::new(&packet[4..]);
    let initial_dwords = cursor.words::<2>()?;
    let context_dwords = cursor.words::<3>()?;
    let string_len = cursor.u32()? as usize;
    if string_len > MAX_MERCHANT_STRING_BYTES || cursor.remaining() != string_len + 12 {
        return Err(NpcInteractionError::InvalidPacket);
    }
    let context_bytes = cursor.take(string_len)?.to_vec();
    let trailing_dwords = cursor.words::<3>()?;
    cursor.finish()?;
    Ok(MerchantBuyRequestV2 {
        initial_dwords,
        context_dwords,
        context_bytes,
        trailing_dwords,
    })
}

fn put_words(out: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        out.extend(value.to_le_bytes());
    }
}

struct WireCursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> WireCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], NpcInteractionError> {
        let end = self
            .offset
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(NpcInteractionError::InvalidPacket)?;
        let bytes = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, NpcInteractionError> {
        le::u32(self.take(4)?, 0).ok_or(NpcInteractionError::InvalidPacket)
    }

    fn words<const N: usize>(&mut self) -> Result<[u32; N], NpcInteractionError> {
        let mut words = [0; N];
        for word in &mut words {
            *word = self.u32()?;
        }
        Ok(words)
    }

    fn boolean(&mut self) -> Result<bool, NpcInteractionError> {
        Ok(self.take(1)?[0] != 0)
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }

    fn finish(&self) -> Result<(), NpcInteractionError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(NpcInteractionError::InvalidPacket)
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
