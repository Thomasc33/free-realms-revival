//! Where the tiles are in the match-three movies (mining, farming, forging, and those like them): all
//! were built on one `Grid`, `game.oGrid`, whose tiles are 40 units wide.
use super::host::number;
use crate::{
    flash::{Film, Value},
    hud::Rect,
};
use glam::Vec2;
use std::collections::HashMap;

pub type Cell = (i32, i32);
/// The value of each tile, and whether it is at rest.
pub type Tiles = HashMap<Cell, (i32, bool)>;

/// The values, as `GameData` in the movies has them.
/// `TILE_VISIBLE`: what is less is no tile.
const VISIBLE: i32 = 200;
pub const WILD: i32 = 200;
pub const KINDS: std::ops::Range<i32> = 400..500;
pub const FALLS: std::ops::Range<i32> = 600..800;
pub const POWERS: std::ops::Range<i32> = 950..960;

const GRID: &str = "game.oGrid.aTiles";
/// The server's largest board.
const MOST: i32 = 14 * 32;
const SIDE: f32 = 40.0;

fn at(film: &mut Film, path: &str) -> f64 {
    number(&film.get(path)).unwrap_or(0.0)
}

/// `None` in another movie, and before the board is there.
pub fn tiles(film: &mut Film) -> Option<Tiles> {
    let count = (at(film, &format!("{GRID}.length")) as i32).min(MOST);
    let tile = |i| {
        let idle = matches!(film.get(&format!("{GRID}.{i}.sState")), Value::String(state) if state == "idle");
        let mut field = |name: &str| at(film, &format!("{GRID}.{i}.{name}")) as i32;
        ((field("nX"), field("nY")), (field("nValue"), idle))
    };
    let tiles: Tiles = (0..count).map(tile).collect();
    (!tiles.is_empty()).then_some(tiles)
}

/// Where the first tile's corner is in the movie.
pub fn corner(film: &mut Film) -> Vec2 {
    let clips = ["mcGame", "mcGame.mcGrid", "mcGame.mcGrid.tiles"];
    clips.iter().map(|clip| Vec2::new(at(film, &format!("{clip}._x")) as f32, at(film, &format!("{clip}._y")) as f32)).sum()
}

pub fn middle(corner: Vec2, (x, y): Cell) -> Vec2 {
    corner + (Vec2::new(x as f32, y as f32) + 0.5) * SIDE
}

/// The board with its gauge and a little around it, once nothing on it moves.
pub fn board(film: &mut Film) -> Option<Rect> {
    const RIM: f32 = 12.0;
    let mut tiles = tiles(film)?;
    // The rest is the empty border, and the holes that tiles drop into.
    tiles.retain(|_, (value, _)| *value >= VISIBLE);
    if tiles.values().any(|(_, idle)| !idle) {
        return None;
    }
    let corner = corner(film);
    let places = || tiles.keys().filter(|(_, y)| *y >= 0).map(|&cell| middle(corner, cell));
    // The gauge of the time stands left of the board: 150 units in the forge, less in the others.
    const GAUGE: f32 = 160.0;
    let min = places().reduce(Vec2::min)? - SIDE * 0.5 - Vec2::new(GAUGE, RIM);
    let max = places().reduce(Vec2::max)? + SIDE * 0.5 + RIM;
    Some(Rect { min, max })
}
