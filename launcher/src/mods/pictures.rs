//! The game's own pictures as .png files, for a modder to draw over. For the player's own use: they
//! come out of the player's own copy of the game and go nowhere else.
use super::{dds, le};
use crate::{Result, character_select::{directory, pack_files, read_at}, io_error};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

/// Of one request.
pub const MOST: usize = 200;

/// Write the game's pictures whose names hold every word of `search` to `to`; how many there were
/// (at most [`MOST`]).
pub fn take_out(client: &Path, search: &str, to: &Path) -> Result<usize> {
    let words: Vec<String> = search.split_whitespace().map(str::to_ascii_lowercase).collect();
    if words.iter().all(|word| word.len() < 3) {
        return Err("Type a part of the picture's name, at least three letters.".into());
    }
    fs::create_dir_all(to).map_err(io_error)?;
    let mut done = HashSet::new();
    for pack in pack_files(client).map_err(io_error)? {
        for (name, offset, size) in directory(&pack).map_err(io_error)? {
            let lower = name.to_ascii_lowercase();
            let Some(stem) = lower.strip_suffix(".dds").filter(|_| words.iter().all(|word| lower.contains(word))) else {
                continue;
            };
            // The first pack that has a name is the one the game uses.
            if !crate::patch::valid_path(&name) || name.contains('/') || !done.insert(lower.clone()) {
                continue;
            }
            let Some(image) = read_at(&pack, offset, size).ok().and_then(|bytes| to_picture(&bytes)) else {
                done.remove(&lower);
                continue;
            };
            image
                .save_with_format(to.join(format!("{stem}.png")), image::ImageFormat::Png)
                .map_err(|_| "The pictures could not be saved.".to_owned())?;
            if done.len() == MOST {
                return Ok(MOST);
            }
        }
    }
    Ok(done.len())
}

/// Where the game's own pictures and models are, looked up once.
#[derive(Default)]
pub(super) struct Originals(std::cell::OnceCell<HashMap<String, (PathBuf, u32, u32)>>);

impl Originals {
    /// A picture or an `.adr` file as the game has it.
    pub(super) fn file(&self, client: &Path, name: &str) -> Option<Vec<u8>> {
        let all = self.0.get_or_init(|| {
            let mut all = HashMap::new();
            for pack in pack_files(client).unwrap_or_default() {
                for (name, offset, size) in directory(&pack).unwrap_or_default() {
                    let lower = name.to_ascii_lowercase();
                    if lower.ends_with(".dds") || lower.ends_with(".adr") {
                        all.entry(lower).or_insert_with(|| (pack.clone(), offset, size));
                    }
                }
            }
            all
        });
        let (pack, offset, size) = all.get(&name.to_ascii_lowercase())?;
        read_at(pack, *offset, *size).ok()
    }

    /// The game keeps shine in the see-through part of many pictures: ground without it glows white.
    /// A picture drawn without any see-through part gets that of the one it stands for.
    pub(super) fn lend_shine(&self, client: &Path, name: &str, image: &mut image::RgbaImage) {
        if image.pixels().any(|pixel| pixel[3] != 255) {
            return;
        }
        let Some(own) = self.file(client, name).and_then(|bytes| to_picture(&bytes)).filter(|own| own.pixels().any(|pixel| pixel[3] != 255)) else {
            return;
        };
        let (width, height) = image.dimensions();
        let own = image::imageops::resize(&own, width, height, image::imageops::FilterType::Triangle);
        for (pixel, own) in image.pixels_mut().zip(own.pixels()) {
            pixel[3] = own[3];
        }
    }
}

/// The largest copy inside a DDS.
pub(super) fn to_picture(bytes: &[u8]) -> Option<image::RgbaImage> {
    let (width, height) = dds(bytes)?;
    let body = bytes.get(128..)?;
    let mut out = image::RgbaImage::new(width, height);
    let kind = bytes.get(84..88)?;
    if le(bytes, 80)? & 4 == 0 {
        let step = le(bytes, 88)? as usize / 8;
        let masks = [le(bytes, 92)?, le(bytes, 96)?, le(bytes, 100)?, le(bytes, 104)?];
        let has_alpha = le(bytes, 80)? & 3 != 0;
        for (pixel, raw) in out.pixels_mut().zip(body.chunks_exact(step)) {
            let mut word = [0; 4];
            word[..step].copy_from_slice(raw);
            let word = u32::from_le_bytes(word);
            let part = |mask: u32| {
                let most = u64::from(mask >> mask.trailing_zeros().min(31));
                (mask != 0).then(|| (u64::from((word & mask) >> mask.trailing_zeros()) * 255 / most) as u8)
            };
            let red = part(masks[0]).unwrap_or(0);
            // One channel alone is a grey picture.
            pixel.0 = [red, part(masks[1]).unwrap_or(red), part(masks[2]).unwrap_or(red), 255];
            if has_alpha {
                pixel.0[3] = part(masks[3]).unwrap_or(255);
            }
        }
        return Some(out);
    }
    let small = kind == b"DXT1";
    let blocks = body.chunks_exact(if small { 8 } else { 16 });
    for (at, block) in blocks.take((width.div_ceil(4) * height.div_ceil(4)) as usize).enumerate() {
        let (left, top) = (at as u32 % width.div_ceil(4) * 4, at as u32 / width.div_ceil(4) * 4);
        let color = &block[block.len() - 8..];
        let (a, b) = (u16::from_le_bytes([color[0], color[1]]), u16::from_le_bytes([color[2], color[3]]));
        let wide = |c: u16| [(c >> 11) * 255 / 31, (c >> 5 & 63) * 255 / 63, (c & 31) * 255 / 31];
        let (from, to) = (wide(a), wide(b));
        let mix = |x: u16, y: u16| -> [u8; 4] {
            let c = |i: usize| ((from[i] * x + to[i] * y) / (x + y)) as u8;
            [c(0), c(1), c(2), 255]
        };
        let palette = if small && a <= b {
            [mix(1, 0), mix(0, 1), mix(1, 1), [0; 4]]
        } else {
            [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)]
        };
        let picks = le(color, 4)?;
        let wide_alpha = u64::from_le_bytes(block[..8].try_into().ok()?);
        for i in 0..16 {
            let (x, y) = (left + i % 4, top + i / 4);
            if x >= width || y >= height {
                continue;
            }
            let mut pixel = palette[(picks >> (2 * i) & 3) as usize];
            if matches!(kind, b"DXT2" | b"DXT3") {
                pixel[3] = (wide_alpha >> (4 * i) & 15) as u8 * 17;
            } else if !small {
                let (low, high) = (u32::from(block[0]), u32::from(block[1]));
                pixel[3] = match (wide_alpha >> (16 + 3 * i) & 7) as u32 {
                    0 => low,
                    1 => high,
                    n if low > high => ((8 - n) * low + (n - 1) * high) / 7,
                    6 => 0,
                    7 => 255,
                    n => ((6 - n) * low + (n - 1) * high) / 5,
                } as u8;
            }
            out.put_pixel(x, y, image::Rgba(pixel));
        }
    }
    Some(out)
}
