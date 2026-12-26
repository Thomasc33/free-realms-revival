//! The client's own map: every zone has a table of square pictures and where they lie. Up is north,
//! which is +x; right is east, +z.
use crate::{hud::Rect, icons::Icon, library::Library, ui::Ui};
use fr_assets::Image;
use glam::{Vec2, Vec3};
use std::collections::HashSet;

pub struct Tile {
    icon: Icon,
    /// The corner with the smallest x and z, and the size, in metres.
    at: Vec2,
    size: Vec2,
}

#[derive(Default)]
pub struct Tiles {
    zone: String,
    tiles: Vec<Tile>,
}

/// What a map shows: the place in its middle (x, z) and how many metres a point is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub middle: Vec2,
    pub metres: f32,
}

impl Look {
    pub fn screen(&self, rect: Rect, place: Vec3) -> Vec2 {
        rect.center() + Vec2::new(place.z - self.middle.y, self.middle.x - place.x) / self.metres
    }
}

fn parse(table: &str) -> Vec<Tile> {
    let tile = |line: &str| {
        let mut cells = line.split('\t').map(str::trim);
        let name = cells.next().filter(|name| !name.is_empty())?;
        let numbers: Vec<f32> = cells.map_while(|cell| cell.parse().ok()).filter(|n: &f32| n.is_finite()).collect();
        let [x, _, z, wide, high, ..] = numbers[..] else { return None };
        (wide > 0.0 && high > 0.0).then(|| Tile { icon: Icon::file(name), at: Vec2::new(x, z), size: Vec2::new(high, wide) })
    };
    table.lines().filter_map(tile).collect()
}

/// Whether a picture shows anything. Most caves and halls have pictures of one colour, and next to them
/// some with a few specks; a true one has hundreds of different blocks (R).
fn drawn(picture: &Image) -> bool {
    const BLOCKS: usize = 100;
    let blocks = picture.mips.first().map(|largest| largest.chunks(8).collect::<HashSet<_>>());
    blocks.is_some_and(|blocks| blocks.len() >= BLOCKS)
}

impl Tiles {
    /// `open`: the open world, whose many pictures all show something.
    pub fn enter(&mut self, library: &Library, zone: &str, open: bool) {
        if self.zone != zone {
            let table = library.read(&format!("{zone}_TileInfo.txt")).unwrap_or_default();
            let mut tiles = parse(&String::from_utf8_lossy(&table));
            // Some zones have the table and not one of its pictures, or only blank ones.
            let shows = |tile: &Tile| {
                let Icon::File(name) = &tile.icon else { return false };
                if open { library.read(name).is_ok() } else { library.image(name).is_ok_and(|picture| drawn(&picture)) }
            };
            if !tiles.iter().any(shows) {
                tiles.clear();
            }
            *self = Self { zone: zone.into(), tiles };
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// The smallest and the greatest x and z.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        self.tiles.iter().fold((Vec2::MAX, Vec2::MIN), |(min, max), tile| (min.min(tile.at), max.max(tile.at + tile.size)))
    }

    pub fn draw(&self, ui: &mut Ui, rect: Rect, look: Look) {
        let outside = ui.hud.clip.replace(rect);
        ui.hud.rect(rect, [0.10, 0.20, 0.28, 1.0]);
        for tile in &self.tiles {
            let west = look.screen(rect, Vec3::new(tile.at.x + tile.size.x, 0.0, tile.at.y));
            // A hair over the edge, or the seams show.
            let place = Rect::new(west, Vec2::new(tile.size.y, tile.size.x) / look.metres + 0.3);
            if place.meets(&rect) {
                ui.icon(place, &tile.icon);
            }
        }
        ui.hud.clip = outside;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn north_is_up_and_east_is_right() {
        let tiles = parse("a.dds\t-128.0\t0.0\t256.0\t128.0\t128.0\nbad\t1\nb.dds\t0\t0\tx\t1\t1\n\nc.dds\t0\t0\t0\t0\t9\n");
        assert_eq!(tiles.len(), 1);
        let tiles = Tiles { zone: String::new(), tiles };
        assert_eq!(tiles.bounds(), (Vec2::new(-128.0, 256.0), Vec2::new(0.0, 384.0)));
        let (rect, look) = (Rect::new(Vec2::ZERO, Vec2::new(200.0, 100.0)), Look { middle: Vec2::new(10.0, 20.0), metres: 2.0 });
        assert_eq!(look.screen(rect, Vec3::new(30.0, 5.0, 20.0)), Vec2::new(100.0, 40.0), "north is up");
        assert_eq!(look.screen(rect, Vec3::new(10.0, 5.0, 40.0)), Vec2::new(110.0, 50.0), "east is right");
    }
}
