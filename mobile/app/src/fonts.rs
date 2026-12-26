//! Text: the client's own TrueType fonts, or plain 8x8 letters where the files are not there, drawn
//! once per size into one texture.
use crate::{gpu::Gpu, library::Library, scene::Layouts};
use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont};
use glam::Vec2;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// Titles and large labels.
    Title,
    Body,
    Bold,
}

/// Where the client keeps them, by [`Face`].
pub const FILES: [&str; 3] =
    ["UI/Resource/Fonts/FreeRealms.ttf", "UI/Resource/Fonts/Vera.ttf", "UI/Resource/Fonts/VeraBd.ttf"];

/// The texture at first, and the largest it grows to when a screen with many pixels fills it.
const FIRST: (u32, u32) = (2048, 1024);
const MOST: u32 = 4096;
/// An 8x8 letter fills this share of the size asked for.
const BITS: f32 = 0.75;

#[derive(Clone, Copy)]
pub struct Glyph {
    /// Texture coordinates of its corners.
    pub uv: [Vec2; 2],
    /// From the pen on the baseline to its top left corner, and its size, in pixels.
    pub offset: Vec2,
    pub size: Vec2,
}

pub struct Fonts {
    gpu: Arc<Gpu>,
    layouts: Arc<Layouts>,
    faces: [Option<FontVec>; 3],
    texture: wgpu::Texture,
    size: (u32, u32),
    pub group: wgpu::BindGroup,
    /// By face, letter and size in pixels. `None` for letters without a picture.
    glyphs: HashMap<(Face, char, u32), Option<Glyph>>,
    /// The next free place, and the height of its row.
    pen: (u32, u32, u32),
    full: bool,
}

/// An empty texture for letters.
fn sheet(gpu: &Gpu, layouts: &Layouts, (width, height): (u32, u32)) -> (wgpu::Texture, wgpu::BindGroup) {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("letters"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let group = layouts.picture(gpu, &texture.create_view(&Default::default()));
    (texture, group)
}

impl Fonts {
    pub fn new(gpu: Arc<Gpu>, layouts: &Arc<Layouts>) -> Self {
        let (texture, group) = sheet(&gpu, layouts, FIRST);
        let (layouts, faces, glyphs) = (layouts.clone(), [None, None, None], HashMap::new());
        Self { gpu, layouts, faces, texture, size: FIRST, group, glyphs, pen: (0, 0, 0), full: false }
    }

    /// Take the fonts of the player's own client.
    pub fn load(&mut self, library: &Library) {
        for (face, file) in self.faces.iter_mut().zip(FILES) {
            *face = library
                .read_loose(file)
                .inspect_err(|error| library.failed(file, error))
                .ok()
                .and_then(|bytes| FontVec::try_from_vec(bytes).ok());
        }
        self.clear();
    }

    fn clear(&mut self) {
        self.glyphs.clear();
        (self.pen, self.full) = ((0, 0, 0), false);
    }

    /// Call between frames: a full texture starts again, larger if it may.
    pub fn tidy(&mut self) {
        if self.full {
            let most = MOST.min(self.gpu.device.limits().max_texture_dimension_2d);
            let size = ((self.size.0 * 2).min(most), (self.size.1 * 2).min(most));
            if size != self.size {
                self.size = size;
                (self.texture, self.group) = sheet(&self.gpu, &self.layouts, size);
            }
            self.clear();
        }
    }

    /// The face itself, or another one of the client's that has the letter.
    fn face(&self, face: Face, letter: char) -> Option<(&FontVec, GlyphId)> {
        [face, Face::Body, Face::Bold].into_iter().find_map(|face| {
            let font = self.faces[face as usize].as_ref()?;
            let id = font.glyph_id(letter);
            (id.0 != 0).then_some((font, id))
        })
    }

    /// ab_glyph's scale is the height from the lowest to the highest letter, not the em.
    fn scale(font: &FontVec, em: f32) -> PxScale {
        PxScale::from(em * font.height_unscaled() / font.units_per_em().unwrap_or(2048.0))
    }

    fn advance(&self, face: Face, letter: char, em: f32) -> f32 {
        self.face(face, letter)
            .map_or(em * BITS, |(font, id)| font.as_scaled(Self::scale(font, em)).h_advance(id))
    }

    /// The width of one line, in the unit of `em`.
    pub fn width(&self, face: Face, em: f32, text: &str) -> f32 {
        text.chars().map(|letter| self.advance(face, letter, em)).sum()
    }

    /// Break a text into lines no wider than `width`.
    pub fn wrap(&self, face: Face, em: f32, text: &str, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let (mut line, mut used) = (String::new(), 0.0);
            for word in paragraph.split_whitespace() {
                let space = if line.is_empty() { 0.0 } else { self.advance(face, ' ', em) };
                let wide = self.width(face, em, word);
                if !line.is_empty() && used + space + wide > width {
                    lines.push(std::mem::take(&mut line));
                    used = 0.0;
                } else if !line.is_empty() {
                    line.push(' ');
                    used += space;
                }
                // A word wider than the line is cut.
                for letter in word.chars() {
                    let step = self.advance(face, letter, em);
                    if wide > width && !line.is_empty() && used + step > width {
                        lines.push(std::mem::take(&mut line));
                        used = 0.0;
                    }
                    line.push(letter);
                    used += step;
                }
            }
            lines.push(line);
        }
        lines
    }

    /// Lay out one line from `pen` (its top left corner), everything in pixels.
    pub fn line(&mut self, face: Face, em: f32, pen: Vec2, text: &str, mut draw: impl FnMut(Glyph, Vec2)) {
        let em = em.clamp(4.0, 200.0);
        let baseline = (pen.y + em * 0.95).round();
        let mut x = pen.x;
        for letter in text.chars() {
            if let Some(glyph) = self.glyph(face, letter, em) {
                draw(glyph, Vec2::new(x.round(), baseline) + glyph.offset);
            }
            x += self.advance(face, letter, em);
        }
    }

    fn glyph(&mut self, face: Face, letter: char, em: f32) -> Option<Glyph> {
        let key = (face, letter, em.round() as u32);
        if let Some(known) = self.glyphs.get(&key) {
            return *known;
        }
        let picture = match self.face(face, letter) {
            Some((font, id)) => {
                let glyph = id.with_scale(Self::scale(font, em.round()));
                font.outline_glyph(glyph).map(|outline| {
                    let bounds = outline.px_bounds();
                    let (w, h) = (bounds.width().ceil() as u32, bounds.height().ceil() as u32);
                    let mut pixels = vec![0; (w * h) as usize];
                    outline.draw(|x, y, share| {
                        if let Some(pixel) = pixels.get_mut((y * w + x) as usize) {
                            *pixel = (share.clamp(0.0, 1.0) * 255.0) as u8;
                        }
                    });
                    (w, h, pixels, Vec2::new(bounds.min.x, bounds.min.y))
                })
            }
            None => bits(letter, em),
        };
        let glyph = match picture {
            None => None,
            Some((w, h, pixels, offset)) => {
                let Some(at) = self.room(w, h) else {
                    self.full = true;
                    return None;
                };
                self.gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        origin: wgpu::Origin3d { x: at.0, y: at.1, z: 0 },
                        ..self.texture.as_image_copy()
                    },
                    &pixels,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: None },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
                let whole = Vec2::new(self.size.0 as f32, self.size.1 as f32);
                let (min, size) = (Vec2::new(at.0 as f32, at.1 as f32), Vec2::new(w as f32, h as f32));
                Some(Glyph { uv: [min / whole, (min + size) / whole], offset, size })
            }
        };
        self.glyphs.insert(key, glyph);
        glyph
    }

    /// Room for a letter, with an empty column and row to its neighbours.
    fn room(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w >= self.size.0 {
            return None;
        }
        let (x, y, row) = &mut self.pen;
        if *x + w >= self.size.0 {
            (*x, *y, *row) = (0, *y + *row, 0);
        }
        if *y + h >= self.size.1 {
            return None;
        }
        let at = (*x, *y);
        *x += w + 1;
        *row = (*row).max(h + 1);
        Some(at)
    }
}

/// An 8x8 letter at any size.
fn bits(letter: char, em: f32) -> Option<(u32, u32, Vec<u8>, Vec2)> {
    let letter = match letter {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2013}' | '\u{2014}' => '-',
        '\u{a0}' => ' ',
        c if c.is_ascii() => c,
        _ => '?',
    };
    let rows = font8x8::legacy::BASIC_LEGACY[letter as usize];
    let side = (em * BITS).round().max(1.0) as u32;
    let lit = |x: u32, y: u32| rows[(y * 8 / side) as usize] >> (x * 8 / side) & 1;
    let pixels = (0..side * side).map(|i| lit(i % side, i / side) * 255).collect();
    (letter != ' ').then_some((side, side, pixels, Vec2::new(0.0, -(side as f32))))
}
