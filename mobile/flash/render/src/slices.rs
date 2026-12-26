//! Not from Ruffle: shapes that stretch by a grid (`DefineScalingGrid`, `scale9Grid`), as the
//! original client's windows and frames do. The corners keep their size, the sides stretch one way
//! and only the middle stretches both ways. Ruffle ignores the grids.
//!
//! A shape is cut along its grid once, when it is registered. Drawn at a scale, its vertices move;
//! the texture stays with them.
use ruffle_render::matrix::Matrix;
use ruffle_render::tessellator::{Draw, Vertex};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use swf::{CharacterId, Rectangle, Twips};
use wgpu::util::DeviceExt;

/// (R) So many sizes of one shape are kept; a window has two or three frames of a kind.
const KEPT: usize = 4;

/// Along one axis: where the whole starts and ends, and the two grid lines between. In pixels of
/// the shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub start: f32,
    pub low: f32,
    pub high: f32,
    pub end: f32,
}

impl Side {
    /// None for a grid that cannot stretch anything.
    pub fn new(start: f32, low: f32, high: f32, end: f32) -> Option<Self> {
        let usable = [start, low, high, end].iter().all(|v| v.is_finite()) && start < end;
        let (low, high) = (low.max(start).min(end), high.max(start).min(end));
        (usable && low < high).then_some(Self { start, low, high, end })
    }

    /// Where the point `at` has to be, so that a scale by `scale` leaves the two ends their size.
    /// Ends that no longer fit shrink together.
    fn moved(&self, at: f32, scale: f32) -> f32 {
        let total = (self.end - self.start) * scale;
        let ends = (self.low - self.start) + (self.end - self.high);
        let keep = if ends > total { total / ends } else { 1.0 };
        let placed = if at <= self.low {
            (at - self.start) * keep
        } else if at >= self.high {
            total - (self.end - at) * keep
        } else {
            let middle = (total - ends * keep) / (self.high - self.low);
            (self.low - self.start) * keep + (at - self.low) * middle
        };
        self.start + placed / scale
    }
}

pub type Grid = [Side; 2];

/// The grids of one player's movies, by the shape they stretch.
pub struct Slices {
    grids: Mutex<HashMap<(CharacterId, [i32; 4]), Grid>>,
    /// Pixels to a movie unit, as `f32` bits: what a shape is drawn at when nothing stretches it.
    unit: AtomicU32,
}

impl Default for Slices {
    fn default() -> Self {
        Self { grids: Mutex::default(), unit: AtomicU32::new(1f32.to_bits()) }
    }
}

fn key(id: CharacterId, b: &Rectangle<Twips>) -> (CharacterId, [i32; 4]) {
    (id, [b.x_min.get(), b.x_max.get(), b.y_min.get(), b.y_max.get()])
}

impl Slices {
    /// Two movies may number their shapes alike, so the bounds tell them apart too.
    pub fn add(&self, id: CharacterId, bounds: &Rectangle<Twips>, grid: Grid) {
        self.grids.lock().unwrap_or_else(PoisonError::into_inner).insert(key(id, bounds), grid);
    }

    pub(crate) fn find(&self, id: CharacterId, bounds: &Rectangle<Twips>) -> Option<Grid> {
        self.grids.lock().unwrap_or_else(PoisonError::into_inner).get(&key(id, bounds)).copied()
    }

    /// The movie is now shown at `pixels` to a unit.
    pub fn show_at(&self, pixels: f32) {
        self.unit.store(pixels.to_bits(), Ordering::Relaxed);
    }

    /// How far `matrix` stretches a shape beyond the size the movie is shown at. (R) The original
    /// counts the stretched clip's own scale only; a clip inside a scaled one keeps its ends here.
    fn stretch(&self, m: &Matrix) -> [f32; 2] {
        let unit = f32::from_bits(self.unit.load(Ordering::Relaxed));
        [m.a.hypot(m.b) / unit, m.c.hypot(m.d) / unit]
    }
}

/// Split every triangle along the four lines of `grid`.
pub fn cut(draw: &mut Draw, grid: &Grid) {
    let (mut vertices, mut indices, mut mask) = (Vec::new(), Vec::new(), 0);
    for (n, triangle) in draw.indices.chunks_exact(3).enumerate() {
        let corners = [0, 1, 2].map(|i| draw.vertices[triangle[i] as usize].clone());
        let mut pieces = vec![corners.to_vec()];
        for (axis, side) in grid.iter().enumerate() {
            for line in [side.low, side.high] {
                pieces = pieces.iter().flat_map(|p| split(p, axis, line)).collect();
            }
        }
        for piece in pieces {
            let first = vertices.len() as u32;
            indices.extend((1..piece.len() as u32 - 1).flat_map(|i| [first, first + i, first + i + 1]));
            vertices.extend(piece);
        }
        if (n + 1) * 3 <= draw.mask_index_count as usize {
            mask = indices.len() as u32;
        }
    }
    (draw.vertices, draw.indices, draw.mask_index_count) = (vertices, indices, mask);
}

/// The parts of a convex outline before and after a line across `axis`.
fn split(outline: &[Vertex], axis: usize, line: f32) -> Vec<Vec<Vertex>> {
    let past = |v: &Vertex| [v.x, v.y][axis] - line;
    let mut parts = [Vec::new(), Vec::new()];
    for (i, a) in outline.iter().enumerate() {
        let b = &outline[(i + 1) % outline.len()];
        let (pa, pb) = (past(a), past(b));
        if pa <= 0.0 {
            parts[0].push(a.clone());
        }
        if pa >= 0.0 {
            parts[1].push(a.clone());
        }
        if pa * pb < 0.0 {
            let t = pa / (pa - pb);
            let mut between = Vertex { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, color: a.color };
            if axis == 0 { between.x = line } else { between.y = line }
            parts[0].push(between.clone());
            parts[1].push(between);
        }
    }
    // One that only touches the line leaves a point or an edge on the other side.
    let flat = |p: &Vec<Vertex>| p.iter().all(|v| past(v) == 0.0);
    parts.into_iter().filter(|p| p.len() > 2 && !flat(p)).collect()
}

/// A registered shape's vertices, to be moved for each scale it is drawn at.
#[derive(Debug)]
pub struct Sliced {
    slices: Arc<Slices>,
    grid: Grid,
    /// The vertex buffer's bytes; every vertex starts with its position.
    bytes: Vec<u8>,
    /// Each draw's part of them, and the size of a vertex there.
    draws: Vec<(Range<u64>, usize)>,
    drawn: Mutex<Vec<([f32; 2], wgpu::Buffer)>>,
}

impl std::fmt::Debug for Slices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Slices")
    }
}

impl Sliced {
    pub fn new(slices: Arc<Slices>, grid: Grid, bytes: Vec<u8>, draws: Vec<(Range<u64>, usize)>) -> Self {
        Self { slices, grid, bytes, draws, drawn: Mutex::default() }
    }

    /// The vertices for a shape drawn with `matrix`; None if the plain ones do.
    pub fn vertices(&self, matrix: &Matrix, device: &wgpu::Device) -> Option<wgpu::Buffer> {
        let scale = self.slices.stretch(matrix);
        let same = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.002 && (a[1] - b[1]).abs() < 0.002;
        if same(scale, [1.0; 2]) || !scale.iter().all(|s| s.is_finite() && *s > 0.0) {
            return None;
        }
        let mut drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, buffer)) = drawn.iter().find(|(at, _)| same(*at, scale)) {
            return Some(buffer.clone());
        }
        let mut bytes = self.bytes.clone();
        for (range, size) in &self.draws {
            for vertex in bytes[range.start as usize..range.end as usize].chunks_exact_mut(*size) {
                for (axis, side) in self.grid.iter().enumerate() {
                    let field = &mut vertex[axis * 4..][..4];
                    let at = f32::from_ne_bytes([field[0], field[1], field[2], field[3]]);
                    field.copy_from_slice(&side.moved(at, scale[axis]).to_ne_bytes());
                }
            }
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Sliced shape"),
            contents: &bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        if drawn.len() == KEPT {
            drawn.remove(0);
        }
        drawn.push((scale, buffer.clone()));
        Some(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::tessellator::DrawType;

    #[test]
    fn corners_keep_their_size_and_no_area_is_lost() {
        let side = Side::new(0.0, 32.0, 64.0, 96.0).unwrap();
        // Three times as wide: 32 pixels at each end, 224 between.
        let shown = |at: f32, scale: f32| side.moved(at, scale) * scale;
        for (at, wanted) in [(0.0, 0.0), (32.0, 32.0), (48.0, 144.0), (64.0, 256.0), (96.0, 288.0)] {
            assert!((shown(at, 3.0) - wanted).abs() < 1e-3, "{at}");
        }
        // Too narrow for both ends: they share what there is.
        assert!((shown(32.0, 0.5) - 24.0).abs() < 1e-3 && (shown(64.0, 0.5) - 24.0).abs() < 1e-3);
        assert!(Side::new(0.0, 5.0, 5.0, 9.0).is_none() && Side::new(0.0, f32::NAN, 5.0, 9.0).is_none());

        let color = swf::Color::WHITE;
        let vertices = [(0.0, 0.0), (96.0, 0.0), (0.0, 96.0), (96.0, 96.0)].map(|(x, y)| Vertex { x, y, color });
        let mut draw = Draw {
            draw_type: DrawType::Color,
            vertices: vertices.to_vec(),
            indices: vec![0, 1, 2, 2, 1, 3],
            mask_index_count: 3,
        };
        cut(&mut draw, &[side; 2]);
        let area = |indices: &[u32]| -> f32 {
            let at = |i: u32| &draw.vertices[i as usize];
            let triangles = indices.chunks_exact(3).map(|t| (at(t[0]), at(t[1]), at(t[2])));
            triangles.map(|(a, b, c)| ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0).sum()
        };
        assert!((area(&draw.indices) - 96.0 * 96.0).abs() < 0.1);
        assert!((area(&draw.indices[..draw.mask_index_count as usize]) - 96.0 * 48.0).abs() < 0.1);
        for t in draw.indices.chunks_exact(3) {
            let xs = [0, 1, 2].map(|i| draw.vertices[t[i] as usize].x);
            let within = |low: f32, high: f32| xs.iter().all(|x| (low..=high).contains(x));
            assert!(within(0.0, 32.0) || within(32.0, 64.0) || within(64.0, 96.0), "{xs:?}");
        }
    }
}
