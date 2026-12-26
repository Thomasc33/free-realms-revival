//! A first character without a creation screen: the client's own starting sets.
use osfr_tools::identity::NativeCreation;
use std::{collections::HashMap, fs, path::Path};

/// The rows of `CharacterCreateItemStartingSets.txt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartingLook {
    HumanMale = 0,
    HumanFemale = 1,
    PixieMale = 2,
    PixieFemale = 3,
}

impl StartingLook {
    pub fn female(self) -> bool {
        matches!(self, Self::HumanFemale | Self::PixieFemale)
    }

    pub fn pixie(self) -> bool {
        matches!(self, Self::PixieMale | Self::PixieFemale)
    }
}

/// The character the original creator opens with. `client` holds the player's own `Resources`.
/// Its ids are creator item ids: the item mappings lead to an item definition, whose PARAM2
/// (column 25) is the id the server is sent (`osfr_tools::identity`, `pinned_looks`).
pub fn new_character(
    client: &Path,
    look: StartingLook,
    first_name: &str,
    last_name: &str,
) -> Result<NativeCreation, String> {
    let tables = client.join("Resources").join("CharacterCreate");
    let set = row(&tables.join("CharacterCreateItemStartingSets.txt"), look as i32)?;
    let mappings = column(&tables.join("CharacterCreateItemMappings.txt"), 5)?;
    let params = column(&tables.join("ItemDefinitions.txt"), 25)?;
    let find = |table: &HashMap<i32, i32>, id: i32| match id {
        0 => Ok(0),
        _ => table.get(&id).copied().ok_or(format!("creator item {id} is missing")),
    };
    let item = |at: usize| find(&mappings, cell(&set, at)?);
    let id = |at: usize| find(&params, item(at)?);
    let clothes = row(&tables.join("CharacterCreateItemClothingSets.txt"), item(12)?)?;
    let mut choices = [0; 21];
    choices[0] = cell(&set, 4)?; // model
    choices[1] = id(13)?; // head
    choices[2] = id(6)?; // hair
    choices[3] = id(if look.pixie() { 11 } else { 9 })?; // (R) wings, or facial hair
    choices[4] = id(10)?; // face paint
    choices[5] = id(5)?; // skin
    choices[7] = cell(&clothes, 4)?; // feet
    choices[8] = cell(&clothes, 5)?; // legs
    choices[9] = cell(&clothes, 6)?; // chest
    choices[18] = id(8)?; // eyes
    choices[19] = id(7)?; // hair colour
    choices[20] = 1; // (R) location, as in a character the original client created
    Ok(creation(choices, first_name, last_name))
}

pub(crate) fn creation(choices: [i32; 21], first_name: &str, last_name: &str) -> NativeCreation {
    NativeCreation {
        first_name: first_name.into(),
        last_name: last_name.into(),
        temporary_first_name: String::new(),
        temporary_last_name: String::new(),
        choices,
    }
}

pub(crate) fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn rows(text: &str) -> impl Iterator<Item = (i32, Vec<&str>)> {
    text.lines().filter_map(|line| {
        let cells: Vec<&str> = line.split('^').collect();
        Some((cells.first()?.parse().ok()?, cells))
    })
}

fn row(path: &Path, id: i32) -> Result<Vec<String>, String> {
    rows(&read(path)?)
        .find(|(key, _)| *key == id)
        .map(|(_, cells)| cells.into_iter().map(str::to_owned).collect())
        .ok_or(format!("{} has no row {id}", path.display()))
}

/// All rows of a table that begin with a number.
pub(crate) fn table(path: &Path) -> Result<Vec<Vec<String>>, String> {
    Ok(rows(&read(path)?).map(|(_, cells)| cells.into_iter().map(str::to_owned).collect()).collect())
}

pub(crate) fn column(path: &Path, at: usize) -> Result<HashMap<i32, i32>, String> {
    Ok(rows(&read(path)?)
        .filter_map(|(id, cells)| Some((id, cells.get(at)?.parse().ok()?)))
        .collect())
}

fn cell(cells: &[String], at: usize) -> Result<i32, String> {
    let number = cells.get(at).and_then(|cell| cell.parse().ok());
    number.ok_or(format!("a creator row has no number in column {at}"))
}
