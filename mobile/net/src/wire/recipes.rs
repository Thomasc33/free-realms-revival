//! The recipes the player has learned (family 63, `recipes::encode_recipe_row`), and the window a
//! crafting station opens (26/25).
use super::{Op, Reader};
use std::collections::BTreeMap;

const FAMILY: u16 = 63;
pub const LIST: Op = Op::Family(FAMILY);
/// A station opens its window.
pub const OPENS: Op = Op::Kind(26, 25);

/// (R) Far more than the game has.
const MAX_RECIPES: u32 = 4_096;
const MAX_PARTS: u32 = 64;

/// The numbers named `name` are ids for [`crate::text`], and icons are image sets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recipe {
    pub id: u32,
    pub name: i32,
    pub icon: i32,
    /// The colour of its picture, 0 for none.
    pub tint: i32,
    /// Which station makes it: 9 smelting, 10 cooking, 12 forging.
    pub station: u32,
    pub parts: Vec<Part>,
    /// What comes out, an item.
    pub makes: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub item: i32,
    pub name: i32,
    pub icon: i32,
    pub tint: i32,
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Recipes(pub BTreeMap<u32, Recipe>);

impl Recipes {
    /// Take in a [`LIST`] message. False when it was not whole; then nothing has changed.
    pub fn read(&mut self, message: &[u8]) -> bool {
        self.take_in(message).is_some()
    }

    fn take_in(&mut self, message: &[u8]) -> Option<()> {
        let mut r = Reader(message);
        if r.u16()? != FAMILY {
            return None;
        }
        match r.take(1)?[0] {
            1 => {
                let new = recipe(&mut r)?;
                if (self.0.len() as u32) < MAX_RECIPES || self.0.contains_key(&new.id) {
                    self.0.insert(new.id, new);
                }
            }
            // Which bag entry holds a part: the item table knows.
            2 => {}
            3 => {
                self.0.remove(&r.u32()?);
            }
            5 => {
                let count = r.u32().filter(|count| *count <= MAX_RECIPES)?;
                let rows = (0..count).map(|_| {
                    let id = r.u32()?;
                    Some((id, recipe(&mut r)?))
                });
                self.0 = rows.collect::<Option<_>>()?;
            }
            _ => return None,
        }
        Some(())
    }
}

fn recipe(r: &mut Reader) -> Option<Recipe> {
    let (id, name, icon, tint) = (r.u32()?, r.i32()?, r.i32()?, r.i32()?);
    r.skip(9)?;
    let station = r.u32()?;
    let count = r.u32().filter(|count| *count <= MAX_PARTS)?;
    let part = |r: &mut Reader| {
        let (name, icon, tint) = (r.i32()?, r.i32()?, r.i32()?);
        r.skip(4)?;
        let count = r.u32()?;
        r.skip(8)?;
        Some(Part { item: r.i32()?, name, icon, tint, count })
    };
    let parts = (0..count).map(|_| part(r)).collect::<Option<_>>()?;
    let makes = r.i32()?;
    r.skip(5)?;
    Some(Recipe { id, name, icon, tint, station, parts, makes })
}

/// The [`Recipe::station`] whose window opens.
pub fn opens(message: &[u8]) -> Option<u32> {
    OPENS.matches(message).then_some(())?;
    let mut r = Reader(message);
    r.skip(4)?;
    r.u32()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::recipes::{RecipeWireComponent, RecipeWireRow, encode_recipe_replace_all};

    #[test]
    fn a_recipe_list_is_read_whole_or_not_at_all() {
        let part = RecipeWireComponent {
            name_id: 5,
            icon_id: 6,
            tint_key: 8,
            description_id: 0,
            required_count: 3,
            inventory_key: 0,
            unknown_20: u32::MAX,
            item_definition_id: 2900,
        };
        let row = RecipeWireRow {
            id: 33,
            name_id: 1,
            icon_id: 2,
            tint_key: 9,
            description_id: 0,
            unknown_1c: 0,
            members_only: false,
            filter_type: 10,
            components: vec![part],
            item_definition_id: 77,
            passes_requirement: true,
            unknown_2c: 0,
        };
        let list = encode_recipe_replace_all(&[(33, row)]).unwrap();
        let mut recipes = Recipes::default();
        assert!(recipes.read(&list));
        let parts = vec![Part { item: 2900, name: 5, icon: 6, tint: 8, count: 3 }];
        assert_eq!(recipes.0[&33], Recipe { id: 33, name: 1, icon: 2, tint: 9, station: 10, parts, makes: 77 });
        for end in 0..list.len() {
            assert!(!recipes.read(&list[..end]) && recipes.0.len() == 1);
        }
        assert!(!recipes.read(&[63, 0, 5, 255, 255, 255, 255]));
        assert!(recipes.read(&[63, 0, 3, 33, 0, 0, 0]) && recipes.0.is_empty());
    }
}
