//! New items of a format 2 mod: `server/items.json`, rows with names for their fields, becomes rows
//! of the item table (`inventory_item_table.rs`), so the server treats them as any other item.
//!
//! A new item has a number from [`NEW_IDS`], where the game itself has none: a mod can add to the
//! game's items but not change them.
use super::{NEW_IDS, NEW_TEXT, bad};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::Path,
};

pub(super) const FILE: &str = "items.json";
/// Where the new rows go, and the table a `like` may also name.
const TABLE: &str = "item-table-supplement.json";
const GAME_TABLE: &str = "item-table.json";
const MAX_ITEMS: usize = 2_000;
const MAX_NAME: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    items: Vec<Item>,
}

/// Every number but `id` may be left out: it is then the one of the item named in `like`, or 0.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: i32,
    /// An item of the game to start from.
    like: Option<i32>,
    name: Option<i32>,
    description: Option<i32>,
    icon: Option<i32>,
    icon_tint: Option<i32>,
    price: Option<i32>,
    class: Option<i32>,
    job: Option<i32>,
    slot: Option<i32>,
    gender: Option<i32>,
    #[serde(rename = "type")]
    kind: Option<i32>,
    category: Option<i32>,
    trail: Option<i32>,
    effect: Option<i32>,
    power: Option<i32>,
    level: Option<i32>,
    rarity: Option<i32>,
    ability: Option<i32>,
    passive: Option<i32>,
    stack: Option<i32>,
    member_discount: Option<i32>,
    param1: Option<i32>,
    param2: Option<i32>,
    model: Option<String>,
    texture: Option<String>,
    tint: Option<String>,
    no_trade: Option<bool>,
    no_sale: Option<bool>,
    members_only: Option<bool>,
    single_use: Option<bool>,
    tintable: Option<bool>,
    no_preview: Option<bool>,
}

/// One row of the table: id, 22 numbers and the flag bits, model, texture, tint.
type Row = (i32, Vec<i32>, String, String, String);
const FLAGS: usize = 22;

impl Item {
    fn row(self, base: Option<&Row>) -> Row {
        let empty = || {
            let mut numbers = vec![0; FLAGS + 1];
            numbers[18] = -1; // no limit to a stack
            (0, numbers, String::new(), String::new(), String::new())
        };
        let mut row = base.cloned().unwrap_or_else(empty);
        row.0 = self.id;
        // In the order of the table's columns (`inventory_item_table.rs` COLUMNS).
        let numbers = [
            self.name, self.description, self.icon, self.icon_tint, self.price, self.class, self.job, self.slot,
            self.gender, self.kind, self.category, self.trail, self.effect, self.power, self.level, self.rarity,
            self.ability, self.passive, self.stack, self.member_discount, self.param1, self.param2,
        ];
        // The colours belong to the copied pictures: the client lays them over new ones as a splash.
        if self.icon.is_some() {
            row.1[3] = 0;
        }
        if self.texture.is_some() {
            row.4.clear();
        }
        for (at, value) in numbers.into_iter().enumerate() {
            row.1[at] = value.unwrap_or(row.1[at]);
        }
        let flags = [
            (0, self.no_trade), (1, self.no_sale), (2, self.members_only), (4, self.single_use), (5, self.tintable),
            (6, self.no_preview),
        ];
        for (bit, value) in flags {
            match value {
                Some(true) => row.1[FLAGS] |= 1 << bit,
                Some(false) => row.1[FLAGS] &= !(1 << bit),
                None => {}
            }
        }
        row.2 = self.model.unwrap_or(row.2);
        row.3 = self.texture.unwrap_or(row.3);
        row.4 = self.tint.unwrap_or(row.4);
        row
    }
}

/// Numbers that name something the client has, and where they stand in a row: a new item takes only
/// one that an item of the game has, or 0. Ability and effect name something too, but the server does
/// not know all of those: whoever makes a mod tries them in the game.
const NAMED: [(&str, usize); 4] = [("class", 5), ("job", 6), ("type", 9), ("category", 10)];

/// Where a player wears or holds something. The client closes when it has no file for one of these on
/// its own figure, so a mistake in a model's name would keep the wearer out of the world.
const WORN: std::ops::RangeInclusive<i32> = 1..=17;
/// Clothes that the client has whole, for all four bodies, but no item of the game wears.
const MORE_CLOTHES: &str = include_str!("more_clothes.txt");

/// What is wrong with a finished row, as far as the row itself tells.
fn mistake(row: &Row) -> Option<String> {
    let (_, numbers, model, texture, tint) = row;
    let limits: [(&str, usize, std::ops::RangeInclusive<i32>); 7] = [
        ("price", 4, 0..=1_000_000_000),
        ("slot", 7, 0..=300),
        ("gender", 8, 0..=2),
        ("level", 14, 0..=20),
        ("stack", 18, -1..=1_000_000),
        ("member_discount", 19, 0..=100),
        ("icon", 2, 0..=*NEW_IDS.end()),
    ];
    for (name, at, limit) in limits {
        if !limit.contains(&numbers[at]) {
            return Some(format!("\"{name}\" takes {} to {}", limit.start(), limit.end()));
        }
    }
    if numbers[0] <= 0 {
        return Some("it needs a \"name\", the number of a text".into());
    }
    if [numbers[0], numbers[1]].iter().any(|text| *text < 0 || *text > *NEW_TEXT.end()) {
        return Some("\"name\" and \"description\" take the number of a text".into());
    }
    if !model.is_empty() && !model.to_ascii_lowercase().ends_with(".adr") {
        return Some("\"model\" takes the name of an .adr file".into());
    }
    let plain = |text: &str| {
        text.len() <= MAX_NAME && text.bytes().all(|b| b.is_ascii_alphanumeric() || b" _-.<>".contains(&b))
    };
    if ![model, texture, tint].into_iter().all(|text| plain(text)) {
        return Some("\"model\", \"texture\" and \"tint\" take letters, digits, spaces and _ - . < >".into());
    }
    None
}

fn table(out: &Path, name: &str) -> io::Result<Option<Value>> {
    match fs::read(out.join(name)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| bad(format!("{name} in the world content: {error}"))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Add the items in `bytes` to the item table in `out`. `new` says which mod brought an id.
pub(super) fn add(bytes: &[u8], id: &str, out: &Path, new: &mut BTreeMap<i32, String>) -> io::Result<()> {
    let wrong = |text: String| bad(format!("{id}: {FILE}: {text}"));
    let file: File = serde_json::from_slice(bytes).map_err(|error| wrong(error.to_string()))?;
    if file.items.len() > MAX_ITEMS {
        return Err(wrong(format!("a mod adds at most {MAX_ITEMS} items")));
    }
    let mut table_json = table(out, TABLE)?.ok_or_else(|| wrong("this server is too old for new items".into()))?;
    let game = table(out, GAME_TABLE)?;
    let mut known: HashMap<i32, Row> = HashMap::new();
    for rows in game.iter().chain([&table_json]).filter_map(|table| table["rows"].as_array()) {
        for row in rows {
            let row: Row = Row::deserialize(row).map_err(|error| wrong(format!("the item table: {error}")))?;
            known.entry(row.0).or_insert(row);
        }
    }
    let named = NAMED.map(|(name, at)| {
        let game = known.iter().filter(|(number, _)| !NEW_IDS.contains(number));
        (name, at, game.filter_map(|(_, row)| row.1.get(at).copied()).chain([0]).collect::<BTreeSet<_>>())
    });
    let game_items = known.iter().filter(|(number, _)| !NEW_IDS.contains(number));
    let mut models: BTreeSet<String> = game_items.map(|(_, row)| row.2.to_ascii_lowercase()).collect();
    models.extend(MORE_CLOTHES.lines().map(str::to_owned));
    let rows = table_json["rows"].as_array_mut().ok_or_else(|| wrong("the item table has no rows".into()))?;
    for item in file.items {
        let number = item.id;
        let wrong = |text: String| wrong(format!("item {number}: {text}"));
        if !NEW_IDS.contains(&number) {
            return Err(wrong(format!("a new item's \"id\" is {} to {}", NEW_IDS.start(), NEW_IDS.end())));
        }
        if let Some(other) = new.get(&number) {
            return Err(wrong(if other == id { "is there twice".into() } else { format!("the mod {other} already uses this number") }));
        }
        let base = match item.like {
            Some(like) => Some(known.get(&like).ok_or_else(|| wrong(format!("there is no item {like} to be \"like\"")))?),
            None => None,
        };
        if base.is_some_and(|base| base.1.len() != FLAGS + 1) {
            return Err(wrong("the item table has other columns".into()));
        }
        let row = item.row(base);
        if let Some(text) = mistake(&row) {
            return Err(wrong(text));
        }
        // Without the game's whole table nobody can tell.
        if let Some((name, at, _)) = named.iter().find(|(_, at, taken)| game.is_some() && !taken.contains(&row.1[*at])) {
            return Err(wrong(format!("no item of the game has the \"{name}\" {}, take the one of an item like yours", row.1[*at])));
        }
        let worn = game.is_some() && WORN.contains(&row.1[7]) && !row.2.is_empty();
        // One of the mod's own needs its row in client/clothing.json (`check_clothes`).
        let model = row.2.to_ascii_lowercase();
        if worn && !models.contains(&model) && !model.starts_with(&super::basics::own_start(id)) {
            return Err(wrong(format!("the game has no clothes with the model {}, take the one of an item of the game", row.2)));
        }
        rows.push(json!(row));
        known.insert(number, row);
        new.insert(number, id.to_owned());
    }
    crate::character_store::replace_bytes(&out.join(TABLE), &serde_json::to_vec(&table_json)?)
}

/// What is worn with a model of the mod's own needs clothes of the game for whoever has no file of it.
pub(super) fn check_clothes(out: &Path, new: &BTreeMap<i32, String>, wear: &[super::basics::Wear]) -> io::Result<()> {
    if let Some(wear) = wear.iter().find(|wear| crate::inventory::missing_models::is_missing(&wear.like)) {
        let why = "has no files for some of the four bodies, take another one";
        return Err(bad(format!("client/clothing.json: the model {} (\"like\") {why}", wear.like)));
    }
    // Without the game's whole table nobody can tell.
    let (Some(added), Some(game)) = (table(out, TABLE)?, table(out, GAME_TABLE)?) else { return Ok(()) };
    let rows = |table: &Value| table["rows"].as_array().cloned().unwrap_or_default();
    let id = |row: &Value| row[0].as_i64().and_then(|id| i32::try_from(id).ok()).unwrap_or(0);
    let model = |row: &Value| row[2].as_str().unwrap_or_default().to_ascii_lowercase();
    let (added, game) = (rows(&added), rows(&game));
    let of_game: BTreeSet<String> =
        game.iter().chain(&added).filter(|row| !NEW_IDS.contains(&id(row))).map(model).collect();
    if let Some(wear) = wear.iter().find(|wear| !of_game.contains(&wear.like.to_ascii_lowercase())) {
        return Err(bad(format!("client/clothing.json: no item of the game has the model {} (\"like\")", wear.like)));
    }
    for row in &added {
        let worn = row[1][7].as_i64().and_then(|slot| i32::try_from(slot).ok()).is_some_and(|slot| WORN.contains(&slot));
        let (model, texture) = (model(row), row[3].as_str().unwrap_or_default());
        let own = |of: &&String| worn && model.starts_with(&super::basics::own_start(of));
        let Some(of) = new.get(&id(row)).filter(own) else { continue };
        let shown = |wear: &super::basics::Wear| wear.file == model && (texture.is_empty() || wear.textures.iter().any(|own| own == texture));
        if !wear.iter().any(shown) {
            return Err(bad(format!(
                "{of}: {FILE}: item {}: \"models\" in client/clothing.json needs a row with the file {model} and the texture {texture:?}, for players without your files",
                id(row)
            )));
        }
    }
    Ok(())
}

/// An icon with a new number needs the picture that has it.
pub(super) fn check_icons(out: &Path, images: &[super::basics::Image]) -> io::Result<()> {
    let Some(table) = table(out, TABLE)? else { return Ok(()) };
    for row in table["rows"].as_array().into_iter().flatten() {
        let (id, icon) = (&row[0], row[1][2].as_i64().unwrap_or(0));
        let new = icon >= i64::from(*NEW_IDS.start());
        if new && !images.iter().any(|image| i64::from(image.id) == icon) {
            return Err(bad(format!("item {id}: there is no image {icon} in any mod's tables/images.json")));
        }
    }
    Ok(())
}
