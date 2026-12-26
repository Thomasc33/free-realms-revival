//! Where the player can stand and what stops them: the terrain and the objects' collision
//! meshes as loose triangles in a coarse grid.
use glam::{Vec2, Vec3};
use std::collections::HashMap;

const CELL_M: f32 = 8.0;
/// Steeper ground than this stops the player instead of carrying them. (R) As the server's
/// `obstacles.rs`.
const WALKABLE: f32 = 0.64; // cos 50 degrees
/// (R) Steeper than this, about 84 degrees, is a wall.
const UPRIGHT: f32 = 0.1;
pub const PLAYER_RADIUS: f32 = 0.4;
/// (R) The highest step the player climbs without jumping.
pub const STEP: f32 = 0.6;

#[derive(Default)]
pub struct Ground {
    /// The part of the land it is, in x and z. What stands on it may stick out.
    area: [Vec2; 2],
    triangles: Vec<[Vec3; 3]>,
    /// So many of them, the first, are the land itself; the others are things on it.
    land: u32,
    cells: HashMap<(i32, i32), Vec<u32>>,
    /// Triangles over so many cells that listing them in each would cost far more than the
    /// triangles do. They are looked at everywhere.
    wide: Vec<u32>,
}

/// (R) Of 700,000 real triangles 181 are wider, the largest over 20,000 cells.
const MOST_CELLS: i64 = 256;

/// (R) The wide triangles of one chunk; the real maximum is 520. Each is looked at in every step.
const MOST_WIDE: usize = 4096;

fn cell(v: f32) -> i32 {
    (v / CELL_M).floor() as i32
}

impl Ground {
    pub fn over(min: Vec2, max: Vec2) -> Self {
        Self { area: [min, max], ..Self::default() }
    }

    pub fn covers(&self, at: Vec3) -> bool {
        let ([min, max], at) = (self.area, Vec2::new(at.x, at.z));
        at.cmpge(min).all() && at.cmplt(max).all()
    }

    pub fn add(&mut self, t: [Vec3; 3]) {
        let (min, max) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        // A damaged mesh must not fill the whole grid.
        if t.iter().any(|p| !p.is_finite()) || (max - min).length() > 2000.0 {
            return;
        }
        let across = |min, max| i64::from(cell(max) - cell(min)) + 1;
        let wide = across(min.x, max.x) * across(min.z, max.z) > MOST_CELLS;
        if wide && self.wide.len() >= MOST_WIDE {
            return;
        }
        let index = self.triangles.len() as u32;
        self.triangles.push(t);
        if wide {
            return self.wide.push(index);
        }
        for x in cell(min.x)..=cell(max.x) {
            for z in cell(min.z)..=cell(max.z) {
                self.cells.entry((x, z)).or_default().push(index);
            }
        }
    }

    /// What was added so far is the land.
    pub fn is_land(&mut self) {
        self.land = self.triangles.len() as u32;
    }

    fn land_near(&self, at: Vec3) -> impl Iterator<Item = &[Vec3; 3]> {
        let near = self.cells.get(&(cell(at.x), cell(at.z)));
        near.into_iter().flatten().chain(&self.wide).filter(|i| **i < self.land).map(|&i| &self.triangles[i as usize])
    }

    /// How high the land is there.
    pub fn land_at(&self, at: Vec3) -> Option<f32> {
        self.land_near(at).filter_map(|t| height_in(t, at)).max_by(f32::total_cmp)
    }

    fn near(&self, at: Vec3) -> impl Iterator<Item = &[Vec3; 3]> {
        let near = self.cells.get(&(cell(at.x), cell(at.z)));
        near.into_iter().flatten().chain(&self.wide).map(|&i| &self.triangles[i as usize])
    }
}

fn normal(t: &[Vec3; 3]) -> Vec3 {
    (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
}

/// The height of a triangle's plane over a point inside its outline.
fn height_in(t: &[Vec3; 3], at: Vec3) -> Option<f32> {
    let [a, b, c] = t;
    let area = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
    if area.abs() < 1e-6 {
        return None;
    }
    let u = ((b.z - c.z) * (at.x - c.x) + (c.x - b.x) * (at.z - c.z)) / area;
    let v = ((c.z - a.z) * (at.x - c.x) + (a.x - c.x) * (at.z - c.z)) / area;
    let w = 1.0 - u - v;
    (u >= -1e-4 && v >= -1e-4 && w >= -1e-4).then_some(u * a.y + v * b.y + w * c.y)
}

fn closest(t: &[Vec3; 3], p: Vec3) -> Vec3 {
    let n = normal(t);
    let inside = (0..3).all(|i| (t[(i + 1) % 3] - t[i]).cross(p - t[i]).dot(n) >= 0.0);
    if inside && n != Vec3::ZERO {
        return p - n * (p - t[0]).dot(n);
    }
    let on_edge = |i: usize| {
        let (a, d) = (t[i], t[(i + 1) % 3] - t[i]);
        a + d * ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0)
    };
    [0, 1, 2]
        .map(on_edge)
        .into_iter()
        .min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
        .unwrap_or(t[0])
}

/// The highest ground to stand on under `feet`, up to one step above it.
pub fn floor<'a>(grounds: impl Iterator<Item = &'a Ground>, feet: Vec3, up: f32) -> Option<f32> {
    grounds
        .flat_map(|g| g.near(feet))
        .filter(|t| normal(t).y.abs() >= WALKABLE)
        .filter_map(|t| height_in(t, feet))
        .filter(|&y| y <= feet.y + up)
        .max_by(f32::total_cmp)
}

/// The ground at `feet` where it is too steep to stand on: its height, up to a little above the feet, and
/// the way down. None where the `floor` is what carries the player, as beside a curb.
pub fn slope<'a>(grounds: impl Iterator<Item = &'a Ground>, feet: Vec3, floor: Option<f32>) -> Option<(f32, Vec2)> {
    let (y, way) = grounds
        .flat_map(|g| g.near(feet))
        .filter_map(|t| {
            let up = normal(t);
            let up = up * up.y.signum();
            // What is nearly upright is a wall, which `push_out` keeps away.
            let steep = (UPRIGHT..WALKABLE).contains(&up.y);
            Some((height_in(t, feet).filter(|_| steep)?, Vec2::new(up.x, up.z).normalize_or_zero()))
        })
        .filter(|&(y, _)| y <= feet.y + STEP + PLAYER_RADIUS)
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    floor.is_none_or(|floor| floor < y - STEP).then_some((y, way))
}

/// Push a player standing at `feet` out of walls.
pub fn push_out<'a>(grounds: impl Iterator<Item = &'a Ground> + Clone, mut feet: Vec3) -> Vec3 {
    for height in [STEP + PLAYER_RADIUS, 1.5] {
        // Look in the cells the body touches, not only the one under its middle.
        let r = PLAYER_RADIUS;
        let mut looked = Vec::with_capacity(4);
        for (dx, dz) in [(-r, -r), (-r, r), (r, -r), (r, r)] {
            let at = feet + Vec3::new(dx, 0.0, dz);
            if looked.contains(&(cell(at.x), cell(at.z))) {
                continue;
            }
            looked.push((cell(at.x), cell(at.z)));
            for t in grounds.clone().flat_map(|g| g.near(at)) {
                if normal(t).y.abs() >= WALKABLE {
                    continue;
                }
                let center = feet + Vec3::Y * height;
                let mut away = center - closest(t, center);
                let distance = away.length();
                away.y = 0.0;
                if distance < r {
                    feet += away.normalize_or_zero() * (r - distance);
                }
            }
        }
    }
    feet
}

/// Whether there is land over a point.
pub fn under_land<'a>(mut grounds: impl Iterator<Item = &'a Ground>, at: Vec3) -> bool {
    grounds.any(|g| g.land_near(at).any(|t| height_in(t, at).is_some_and(|y| y > at.y)))
}

/// Whether the way from one point to another goes through the land, and then whether it leads under it.
pub fn passed<'a>(grounds: impl Iterator<Item = &'a Ground> + Clone, from: Vec3, to: Vec3) -> Option<bool> {
    let mut looked = Vec::with_capacity(2);
    for at in [from, to] {
        if looked.contains(&(cell(at.x), cell(at.z))) {
            continue;
        }
        looked.push((cell(at.x), cell(at.z)));
        for t in grounds.clone().flat_map(|g| g.land_near(at)) {
            let up = normal(t);
            let up = up * up.y.signum();
            let [before, after] = [from, to].map(|at| up.dot(at - t[0]));
            if up.y == 0.0 || (before >= 0.0) == (after >= 0.0) {
                continue;
            }
            if height_in(t, from.lerp(to, before / (before - after))).is_some() {
                return Some(before >= 0.0);
            }
        }
    }
    None
}

/// How far along `ray` (from `from`, up to `reach`) nothing is in the way.
pub fn clear<'a>(grounds: impl Iterator<Item = &'a Ground> + Clone, from: Vec3, ray: Vec3, reach: f32) -> f32 {
    let mut nearest = reach;
    let mut looked = Vec::new();
    let steps = (reach / (CELL_M * 0.25)).ceil().max(1.0) as usize;
    for i in 0..=steps {
        let at = from + ray * (reach * i as f32 / steps as f32);
        if looked.contains(&(cell(at.x), cell(at.z))) {
            continue;
        }
        looked.push((cell(at.x), cell(at.z)));
        for t in grounds.clone().flat_map(|g| g.near(at)) {
            let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
            let p = ray.cross(e2);
            let det = e1.dot(p);
            if det.abs() < 1e-8 {
                continue;
            }
            let s = from - t[0];
            let u = s.dot(p) / det;
            let q = s.cross(e1);
            let v = ray.dot(q) / det;
            let hit = e2.dot(q) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && hit > 0.0 && hit < nearest {
                nearest = hit;
            }
        }
    }
    nearest
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40 m floor at height 1 with a wall along z at x = 5.
    fn yard() -> Ground {
        let mut g = Ground::default();
        let v = Vec3::new;
        g.add([v(-20.0, 1.0, -20.0), v(20.0, 1.0, -20.0), v(-20.0, 1.0, 20.0)]);
        g.add([v(20.0, 1.0, 20.0), v(20.0, 1.0, -20.0), v(-20.0, 1.0, 20.0)]);
        g.add([v(5.0, 1.0, -20.0), v(5.0, 1.0, 20.0), v(5.0, 9.0, -20.0)]);
        g.add([v(5.0, 9.0, 20.0), v(5.0, 1.0, 20.0), v(5.0, 9.0, -20.0)]);
        g
    }

    #[test]
    fn floors_carry_from_above_and_within_a_step() {
        let g = yard();
        let at = |y| floor([&g].into_iter(), Vec3::new(3.0, y, 7.0), STEP);
        assert_eq!(at(4.0), Some(1.0));
        assert_eq!(at(0.5), Some(1.0));
        assert_eq!(at(0.0), None, "too high to step on");
        assert_eq!(floor([&g].into_iter(), Vec3::new(30.0, 4.0, 0.0), STEP), None);
    }

    #[test]
    fn walls_stop_from_both_sides() {
        let g = yard();
        for (from, to) in [(4.8, 4.6), (5.1, 5.4), (4.0, 4.0)] {
            let feet = push_out([&g].into_iter(), Vec3::new(from, 1.0, 3.0));
            assert!((feet.x - to).abs() < 1e-3, "{from} -> {feet}");
            assert_eq!((feet.y, feet.z), (1.0, 3.0));
        }
    }

    #[test]
    fn a_ray_ends_at_the_first_wall() {
        let g = yard();
        let hit = clear([&g].into_iter(), Vec3::new(0.0, 2.0, 0.0), Vec3::X, 12.0);
        assert!((hit - 5.0).abs() < 1e-3);
        assert_eq!(clear([&g].into_iter(), Vec3::new(0.0, 2.0, 0.0), -Vec3::X, 12.0), 12.0);
    }

    #[test]
    fn damaged_triangles_are_left_out() {
        let mut g = Ground::default();
        g.add([Vec3::ZERO, Vec3::X * 1e9, Vec3::Z]);
        g.add([Vec3::ZERO, Vec3::NAN, Vec3::Z]);
        assert!(g.triangles.is_empty());
    }

    #[test]
    fn huge_triangles_carry_without_filling_the_grid() {
        let mut g = Ground::default();
        for i in 0..30_000 {
            g.add([Vec3::ZERO, Vec3::X * 1400.0, Vec3::new(0.0, i as f32 * 0.0001, 1400.0)]);
        }
        assert_eq!((g.cells.len(), g.wide.len(), g.triangles.len()), (0, MOST_WIDE, MOST_WIDE));
        let feet = Vec3::new(600.0, 2.0, 600.0);
        assert!(floor([&g].into_iter(), feet, STEP).is_some_and(|y| (0.0..2.0).contains(&y)));
    }
}
