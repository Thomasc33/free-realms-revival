//! The shapes of a movie that stretch by a grid. 168 of the client's movies have some: windows,
//! frames, bars. Ruffle reads the grids but stretches the whole shape, so the renderer does it
//! (`render/src/slices.rs`).
use ruffle_core::swf::{self, CharacterId, Matrix, PlaceObjectAction, Rectangle, Tag, Twips};
use ruffle_render_wgpu::slices::{Side, Slices};
use std::collections::HashMap;

/// Tell `slices` of every grid in a converted movie. A damaged one has none.
pub fn find(movie: &[u8], slices: &Slices) {
    let Ok(movie) = swf::decompress_swf(movie) else { return };
    let Ok(movie) = swf::parse_swf(&movie) else { return };
    let mut shapes = HashMap::new();
    let mut sprites = HashMap::new();
    for tag in &movie.tags {
        match tag {
            Tag::DefineShape(shape) => drop(shapes.insert(shape.id, shape.shape_bounds)),
            Tag::DefineSprite(sprite) => drop(sprites.insert(sprite.id, &sprite.tags)),
            _ => {}
        }
    }
    for tag in &movie.tags {
        let Tag::DefineScalingGrid { id, splitter_rect } = tag else { continue };
        let Some(tags) = sprites.get(id) else { continue };
        sprite(tags, splitter_rect, &shapes, slices);
    }
}

type Shapes = HashMap<CharacterId, Rectangle<Twips>>;

/// All shapes in the stretched clip share its grid and its outer edge.
fn sprite(tags: &[Tag], grid: &Rectangle<Twips>, shapes: &Shapes, slices: &Slices) {
    let mut parts = Vec::new();
    for tag in tags {
        let Tag::PlaceObject(place) = tag else { continue };
        let PlaceObjectAction::Place(id) = place.action else { continue };
        let matrix = place.matrix.unwrap_or(Matrix::IDENTITY);
        let upright = matrix.b.to_f32() == 0.0 && matrix.c.to_f32() == 0.0;
        if let Some(bounds) = shapes.get(&id).filter(|_| upright) {
            let along = |scale: f32, offset: Twips, low: Twips, high: Twips| {
                let at = |v: Twips| v.to_pixels() as f32 * scale + offset.to_pixels() as f32;
                (scale, offset.to_pixels() as f32, at(low).min(at(high)), at(low).max(at(high)))
            };
            let x = along(matrix.a.to_f32(), matrix.tx, bounds.x_min, bounds.x_max);
            let y = along(matrix.d.to_f32(), matrix.ty, bounds.y_min, bounds.y_max);
            parts.push((id, bounds, [x, y]));
        }
    }
    let edge = |axis: usize| {
        let start = parts.iter().map(|p| p.2[axis].2).fold(f32::INFINITY, f32::min);
        (start, parts.iter().map(|p| p.2[axis].3).fold(f32::NEG_INFINITY, f32::max))
    };
    let edges = [edge(0), edge(1)];
    let lines = [(grid.x_min, grid.x_max), (grid.y_min, grid.y_max)];
    for (id, bounds, places) in &parts {
        // The same lines, in the shape's own pixels. (R) A mirrored part keeps Ruffle's stretching.
        let side = |axis: usize| {
            let (scale, offset, ..) = places[axis];
            let own = |v: f32| (v - offset) / scale;
            let line = |v: Twips| own(v.to_pixels() as f32);
            let (start, end) = edges[axis];
            Side::new(own(start), line(lines[axis].0), line(lines[axis].1), own(end))
        };
        if let (Some(x), Some(y)) = (side(0), side(1)) {
            slices.add(*id, bounds, [x, y]);
        }
    }
}
