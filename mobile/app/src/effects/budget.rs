//! What effects may cost and do on the screen: the area they cover, and the setting "Fewer flashes".
use crate::scene::EffectQuad;
use fr_assets::effects::Blend;
use glam::Vec2;
use std::{path::PathBuf, sync::Arc};

/// (R) How often effects may cover the whole screen, one over another, in one picture. Large thin
/// sprites cost a phone its frame rate long before their number does. `screens` in the file of
/// [`Wishes`] sets another value.
const SCREENS: f32 = if cfg!(any(target_os = "ios", target_os = "android")) { 8.0 } else { 24.0 };

/// What the player wants of effects; `effects.txt` beside the save keeps it.
#[derive(Default)]
pub struct Wishes {
    fewer_flashes: Option<bool>,
    /// The phone's own settings ask for calm; what the player chose here goes first.
    pub system: bool,
    screens: Option<f32>,
    file: Option<PathBuf>,
}

impl Wishes {
    pub fn open(file: PathBuf) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let value = |name: &str| {
            let line = text.lines().find_map(|line| line.trim().strip_prefix(name))?;
            line.trim().parse::<f32>().ok().filter(|value| value.is_finite())
        };
        let fewer_flashes = value("fewer_flashes").map(|value| value > 0.0);
        Self { fewer_flashes, system: false, screens: value("screens"), file: Some(file) }
    }

    pub fn fewer_flashes(&self) -> bool {
        self.fewer_flashes.unwrap_or(self.system)
    }

    pub fn set_fewer_flashes(&mut self, on: bool) {
        self.fewer_flashes = Some(on);
        let screens = self.screens.map(|screens| format!("screens {screens}\n")).unwrap_or_default();
        if let Some(file) = &self.file
            && let Err(error) = std::fs::write(file, format!("fewer_flashes {}\n{screens}", u8::from(on)))
        {
            log::warn!("{}: {error}", file.display());
        }
    }

    pub fn screens(&self) -> f32 {
        self.screens.unwrap_or(SCREENS).clamp(0.5, 1000.0)
    }
}

/// One quad, the screens it covers, and a number from 0 to 1 that its particle keeps.
pub struct Bit {
    pub quad: EffectQuad,
    pub area: f32,
    pub rank: f32,
}

/// What one emitter of an effect shows.
pub struct Layer {
    pub distance: f32,
    /// The player's own.
    pub mine: bool,
    pub blend: Blend,
    pub material: Arc<wgpu::BindGroup>,
    pub bits: Vec<Bit>,
}

impl Layer {
    fn area(&self) -> f32 {
        self.bits.iter().map(|bit| bit.area).sum()
    }

    pub fn dim(&mut self, by: f32) {
        self.bits.iter_mut().for_each(|bit| [&mut bit.quad.color0, &mut bit.quad.color1].into_iter().for_each(|c| c[3] *= by));
    }

    /// Keep this share of the particles. With `denser` the rest cover more, so that it looks much the same.
    fn thin(&mut self, share: f32, denser: bool) {
        /// (R) Fewer than that cannot stand for the others.
        const DENSER: f32 = 4.0;
        self.bits.retain(|bit| bit.rank < share);
        for bit in &mut self.bits {
            // Those next to go are faint already.
            let left = ((share - bit.rank) / (share * 0.25)).min(1.0);
            for color in [&mut bit.quad.color0, &mut bit.quad.color1] {
                if denser && (0.0..1.0).contains(&color[3]) {
                    color[3] = 1.0 - (1.0 - color[3]).powf((1.0 / share).min(DENSER));
                }
                color[3] *= left;
            }
        }
    }
}

/// Which share of each area may stay so that all together are `most`: the largest give first.
fn shares(areas: &[f32], most: f32) -> Vec<f32> {
    let mut sorted = areas.to_vec();
    sorted.sort_by(f32::total_cmp);
    let (mut left, mut cap) = (most, f32::INFINITY);
    for (i, area) in sorted.iter().enumerate() {
        let even = left / (sorted.len() - i) as f32;
        if *area > even {
            cap = even;
            break;
        }
        left -= area;
    }
    areas.iter().map(|area| if *area > cap { cap / area } else { 1.0 }).collect()
}

/// Keep the picture at about `most` screens; the player's own effects give last. A few large particles can
/// miss it, and the others keep a quarter of it even when the player's own fill it.
pub fn limit(layers: &mut [Layer], most: f32, denser: bool) {
    let own: f32 = layers.iter().filter(|layer| layer.mine).map(Layer::area).sum();
    for (mine, most) in [(true, most), (false, (most - own).max(most * 0.25))] {
        let mut some: Vec<&mut Layer> = layers.iter_mut().filter(|layer| layer.mine == mine).collect();
        let areas: Vec<f32> = some.iter().map(|layer| layer.area()).collect();
        for (layer, share) in some.iter_mut().zip(shares(&areas, most)) {
            if share < 1.0 {
                layer.thin(share, denser);
            }
        }
    }
}

/// "Fewer flashes": how strongly effects cover each cell of the picture, all of them together, and the
/// most of it that was there lately. All effects are dimmed alike until no more than a small part of the
/// picture had more than [`Glare::ALL`] of them or more than [`Glare::ONE`] of a single particle, so it
/// does not matter how many there are, where they are, or whether they take turns.
pub struct Glare {
    /// In each cell all quads together, and the strongest.
    now: [[f32; 2]; COLUMNS * ROWS],
    /// How often that is the limit.
    lately: [f32; COLUMNS * ROWS],
}

const COLUMNS: usize = 32;
const ROWS: usize = 16;

impl Default for Glare {
    fn default() -> Self {
        Self { now: [[0.0; 2]; COLUMNS * ROWS], lately: [0.0; COLUMNS * ROWS] }
    }
}

impl Glare {
    /// (R) Cells that may have more: a tenth of the picture. The guideline WCAG 2.3.1 draws the line at a
    /// quarter.
    const SPARED: usize = COLUMNS * ROWS / 10;
    /// (R) Opacities added up, and that of one particle, whose large sheets are seldom as clear as smoke.
    /// Measured with some 200 mixes of flashing effects, large, many, at the edge, in turns and set anew
    /// all the time: none flashes over a tenth of the picture, and with 0.4 for one some do.
    const ALL: f32 = 2.0;
    const ONE: f32 = 0.25;
    /// (R) Seconds in which what was there fades from memory. What flashes three times a second comes back
    /// sooner; longer, and one large effect hides the small ones after it.
    const MEMORY_S: f32 = 1.0;

    pub fn pass(&mut self, dt: f32) {
        let left = (-dt.max(0.0) / Self::MEMORY_S).exp();
        self.lately.iter_mut().for_each(|cell| *cell *= left);
    }

    pub fn begin(&mut self) {
        self.now.fill([0.0; 2]);
    }

    /// Count a quad in every cell that it touches; the picture goes from -1 to 1 both ways.
    pub fn add(&mut self, middle: Vec2, along: Vec2, across: Vec2, strength: f32) {
        let half = Vec2::new(1.0 / COLUMNS as f32, 1.0 / ROWS as f32);
        let reach = along.abs() + across.abs();
        if !(middle.is_finite() && reach.is_finite() && strength > 0.0) {
            return;
        }
        let cell = |at: f32, half: f32, most: usize| (((at + 1.0) / (2.0 * half)).max(0.0) as usize).min(most);
        let (from, to) = (middle - reach, middle + reach);
        if from.max_element() >= 1.0 || to.min_element() <= -1.0 {
            return;
        }
        let strength = strength.min(100.0);
        let area = along.perp_dot(across).abs();
        let wide = |side: Vec2| half.x * side.y.abs() + half.y * side.x.abs();
        for row in cell(from.y, half.y, ROWS - 1)..=cell(to.y, half.y, ROWS - 1) {
            for column in cell(from.x, half.x, COLUMNS - 1)..=cell(to.x, half.x, COLUMNS - 1) {
                let way = half * Vec2::new((2 * column + 1) as f32, (2 * row + 1) as f32) - Vec2::ONE - middle;
                if way.perp_dot(across).abs() <= area + wide(across) && way.perp_dot(along).abs() <= area + wide(along) {
                    let [all, one] = &mut self.now[row * COLUMNS + column];
                    (*all, *one) = (*all + strength, one.max(strength));
                }
            }
        }
    }

    /// What everything counted has to be dimmed by.
    pub fn share(&mut self) -> f32 {
        for (lately, [all, one]) in self.lately.iter_mut().zip(&self.now) {
            *lately = lately.max(all / Self::ALL).max(one / Self::ONE);
        }
        let mut cells = self.lately;
        let (_, most, _) = cells.select_nth_unstable_by(Self::SPARED, |a, b| b.total_cmp(a));
        1.0 / most.max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_give_first() {
        assert_eq!(shares(&[1.0, 2.0], 8.0), [1.0, 1.0]);
        assert_eq!(shares(&[20.0, 1.0, 5.0, 10.0], 13.0), [0.2, 1.0, 0.8, 0.4]);
        assert_eq!(shares(&[], 8.0), [0.0; 0]);
    }

    #[test]
    fn effects_that_take_turns_share_one_limit() {
        let shown = |glare: &mut Glare, places: &[f32], half: Vec2| {
            glare.pass(0.1);
            glare.begin();
            places.iter().for_each(|x| glare.add(Vec2::new(*x, 0.0), Vec2::X * half.x, Vec2::Y * half.y, Glare::ONE * 4.0));
            glare.share()
        };
        // Something small may shine, and so may what is beside the picture.
        let mut glare = Glare::default();
        assert_eq!([0.0, 1.3].map(|x| shown(&mut glare, &[x], Vec2::splat(0.2))), [1.0, 1.0]);
        // Two that alone are small enough are not when they take turns, wherever they are.
        let mut glare = Glare::default();
        assert_eq!(shown(&mut glare, &[-0.98], Vec2::new(0.2, 0.6)), 1.0);
        assert!(shown(&mut glare, &[0.98], Vec2::new(0.2, 0.6)) < 0.3);
        // A sheet over everything counts in full, and is not forgotten at once.
        assert_eq!(shown(&mut glare, &[0.0], Vec2::splat(9.0)), 0.25);
        assert!(shown(&mut glare, &[], Vec2::ONE) < 0.28);
    }
}
