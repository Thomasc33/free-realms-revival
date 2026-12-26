//! Textures: DDS (BC1-BC3 and the uncompressed formats the packs use) and the plain TGAs of the
//! sky. GPUs without BC support get [`Image::to_rgba`].
use crate::{Error, Reader, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Rgba8,
}

impl Format {
    /// Bytes of a `width` x `height` image, padded to whole 4x4 blocks for BC formats.
    pub fn size(self, width: u32, height: u32) -> usize {
        let blocks = width.div_ceil(4) as usize * height.div_ceil(4) as usize;
        match self {
            Format::Bc1 => blocks * 8,
            Format::Bc2 | Format::Bc3 => blocks * 16,
            Format::Rgba8 => width as usize * height as usize * 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Largest first, each half the size of the one before (never below 1).
    pub mips: Vec<Vec<u8>>,
}

const MAX_SIDE: u32 = 8192;

pub fn mip_size(width: u32, height: u32, level: usize) -> (u32, u32) {
    ((width >> level).max(1), (height >> level).max(1))
}

/// Read a DDS file. A cube map gives its first face.
pub fn parse_dds(bytes: &[u8]) -> Result<Image> {
    let mut r = Reader::new(bytes, "DDS");
    r.magic(b"DDS ")?;
    r.take(8)?;
    let (height, width) = (r.u32()?, r.u32()?);
    r.take(8)?;
    let levels = r.u32()?.clamp(1, 16) as usize;
    r.take(44 + 4)?;
    let flags = r.u32()?;
    let four_cc = r.take(4)?;
    let bits = r.u32()?;
    let masks = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
    r.take(20)?;
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::Limit("DDS"));
    }
    let format = match four_cc {
        _ if flags & 4 == 0 => Format::Rgba8,
        b"DXT1" => Format::Bc1,
        b"DXT2" | b"DXT3" => Format::Bc2,
        b"DXT4" | b"DXT5" => Format::Bc3,
        _ => return Err(Error::Unsupported("DDS")),
    };
    let texel = bits as usize / 8;
    if format == Format::Rgba8 && !(1..=4).contains(&texel) {
        return Err(Error::Unsupported("DDS"));
    }
    let mut mips = Vec::new();
    for level in 0..levels {
        let (w, h) = mip_size(width, height, level);
        let size = match format {
            Format::Rgba8 => w as usize * h as usize * texel,
            _ => format.size(w, h),
        };
        let Ok(data) = r.take(size) else {
            // Some files stop short of their last levels; the ones that are there are good.
            if level > 0 { break } else { return Err(Error::Truncated("DDS")) }
        };
        mips.push(match format {
            Format::Rgba8 => data.chunks_exact(texel).flat_map(|t| unmask(t, masks)).collect(),
            _ => data.to_vec(),
        });
        if (w, h) == (1, 1) {
            break;
        }
    }
    Ok(Image { format, width, height, mips })
}

/// One uncompressed texel to RGBA. A format with only one colour mask is greyscale.
fn unmask(texel: &[u8], masks: [u32; 4]) -> [u8; 4] {
    let mut word = [0; 4];
    word[..texel.len()].copy_from_slice(texel);
    let word = u32::from_le_bytes(word);
    let channel = |mask: u32, missing: u8| {
        if mask == 0 {
            return missing;
        }
        let max = u64::from(mask >> mask.trailing_zeros());
        (u64::from((word & mask) >> mask.trailing_zeros()) * 255 / max) as u8
    };
    let red = channel(masks[0], 0);
    let grey = masks[1] == 0 && masks[2] == 0;
    [
        red,
        if grey { red } else { channel(masks[1], 0) },
        if grey { red } else { channel(masks[2], 0) },
        channel(masks[3], 255),
    ]
}

/// The sky's uncompressed 24- and 32-bit TGA files.
pub fn parse_tga(bytes: &[u8]) -> Result<Image> {
    let mut r = Reader::new(bytes, "TGA");
    let id = r.u8()? as usize;
    let kind = r.u16()? >> 8;
    r.take(9)?;
    let (width, height) = (u32::from(r.u16()?), u32::from(r.u16()?));
    let texel = r.u8()? as usize / 8;
    let top_down = r.u8()? & 0x20 != 0;
    r.take(id)?;
    if kind != 2 || !(3..=4).contains(&texel) || width == 0 || height == 0 {
        return Err(Error::Unsupported("TGA"));
    }
    let row = width as usize * texel;
    let data = r.take(row * height as usize)?;
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        let y = if top_down { y } else { height as usize - 1 - y };
        for t in data[y * row..][..row].chunks_exact(texel) {
            out.extend([t[2], t[1], t[0], *t.get(3).unwrap_or(&255)]);
        }
    }
    Ok(Image { format: Format::Rgba8, width, height, mips: vec![out] })
}

fn expand_565(c: u16) -> [u8; 3] {
    let (r, g, b) = (c >> 11, c >> 5 & 63, c & 31);
    [(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]
}

/// Decode a BC1-style colour block; `opaque` blocks (BC2, BC3) always use four colours.
fn colours(block: &[u8], opaque: bool) -> [[u8; 4]; 16] {
    let (c0, c1) =
        (u16::from_le_bytes([block[0], block[1]]), u16::from_le_bytes([block[2], block[3]]));
    let (a, b) = (expand_565(c0), expand_565(c1));
    let mix = |wa: u16, wb: u16| {
        let mut out = [255; 4];
        for i in 0..3 {
            out[i] = ((u16::from(a[i]) * wa + u16::from(b[i]) * wb) / (wa + wb)) as u8;
        }
        out
    };
    let palette = if opaque || c0 > c1 {
        [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)]
    } else {
        [mix(1, 0), mix(0, 1), mix(1, 1), [0; 4]]
    };
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    std::array::from_fn(|i| palette[(bits >> (2 * i) & 3) as usize])
}

fn block(format: Format, bytes: &[u8]) -> [[u8; 4]; 16] {
    if format == Format::Bc1 {
        return colours(bytes, false);
    }
    let mut out = colours(&bytes[8..], true);
    let alpha = u64::from_le_bytes(bytes[..8].try_into().expect("a block has 16 bytes"));
    if format == Format::Bc2 {
        for (i, texel) in out.iter_mut().enumerate() {
            texel[3] = (alpha >> (4 * i) & 15) as u8 * 17;
        }
        return out;
    }
    let (a, b) = (alpha as u16 & 255, alpha as u16 >> 8);
    for (i, texel) in out.iter_mut().enumerate() {
        let code = (alpha >> (16 + 3 * i) & 7) as u16;
        texel[3] = match code {
            0 => a,
            1 => b,
            _ if a > b => ((8 - code) * a + (code - 1) * b) / 7,
            6 => 0,
            7 => 255,
            _ => ((6 - code) * a + (code - 1) * b) / 5,
        } as u8;
    }
    out
}

impl Image {
    /// Decode every level to RGBA8, for GPUs without BC textures.
    pub fn to_rgba(&self) -> Image {
        let mips = (0..self.mips.len()).map(|level| self.level_rgba(level)).collect();
        Image { format: Format::Rgba8, width: self.width, height: self.height, mips }
    }

    fn level_rgba(&self, level: usize) -> Vec<u8> {
        let data = &self.mips[level];
        if self.format == Format::Rgba8 {
            return data.clone();
        }
        let (w, h) = mip_size(self.width, self.height, level);
        let (w, h) = (w as usize, h as usize);
        let mut out = vec![0; w * h * 4];
        let size = self.format.size(4, 4);
        for (i, bytes) in data.chunks_exact(size).enumerate() {
            let (bx, by) = (i % w.div_ceil(4) * 4, i / w.div_ceil(4) * 4);
            for (t, texel) in block(self.format, bytes).into_iter().enumerate() {
                let (x, y) = (bx + t % 4, by + t / 4);
                if x < w && y < h {
                    out[(y * w + x) * 4..][..4].copy_from_slice(&texel);
                }
            }
        }
        out
    }

    /// Drop the largest levels until neither side exceeds `side`. An image without smaller
    /// levels stays as it is.
    pub fn shrink(&mut self, side: u32) {
        while self.mips.len() > 1 && self.width.max(self.height) > side {
            self.mips.remove(0);
            (self.width, self.height) = mip_size(self.width, self.height, 1);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn dds(width: u32, height: u32, levels: u32, four_cc: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = b"DDS ".to_vec();
        let words = [124, 0, height, width, 0, 0, levels];
        out.extend(words.iter().flat_map(|w: &u32| w.to_le_bytes()));
        out.extend([0; 44]);
        out.extend(32u32.to_le_bytes());
        out.extend(if four_cc == b"\0\0\0\0" { 0x40u32 } else { 4 }.to_le_bytes());
        out.extend(four_cc);
        out.extend([32, 0xff_0000, 0xff00, 0xff, 0xff00_0000].iter().flat_map(|w: &u32| w.to_le_bytes()));
        out.extend([0; 20]);
        assert_eq!(out.len(), 128);
        out.extend(data);
        out
    }

    #[test]
    fn bc1_decodes_its_palette_and_clips_to_the_image() {
        // c0 red > c1 blue; the first four texels use codes 0, 1, 2, 3.
        let block = [0x00, 0xf8, 0x1f, 0x00, 0b1110_0100, 0, 0, 0];
        let image = parse_dds(&dds(4, 4, 1, b"DXT1", &block)).unwrap();
        let rgba = image.to_rgba();
        assert_eq!(&rgba.mips[0][..8], &[255, 0, 0, 255, 0, 0, 255, 255]);
        assert_eq!(&rgba.mips[0][8..16], &[170, 0, 85, 255, 85, 0, 170, 255]);
        let small = parse_dds(&dds(2, 1, 1, b"DXT1", &block)).unwrap().to_rgba();
        assert_eq!(small.mips[0].len(), 8);
    }

    #[test]
    fn bc2_and_bc3_carry_alpha() {
        let colour = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
        let bc2 = [&[0x0f, 0, 0, 0, 0, 0, 0, 0][..], &colour].concat();
        let rgba = parse_dds(&dds(4, 4, 1, b"DXT3", &bc2)).unwrap().to_rgba();
        assert_eq!((rgba.mips[0][3], rgba.mips[0][7]), (255, 0));
        let bc3 = [&[200, 100, 0b000_001, 0, 0, 0, 0, 0][..], &colour].concat();
        let rgba = parse_dds(&dds(4, 4, 1, b"DXT5", &bc3)).unwrap().to_rgba();
        assert_eq!((rgba.mips[0][3], rgba.mips[0][7]), (100, 200));
    }

    #[test]
    fn uncompressed_texels_become_rgba_and_short_files_fail() {
        let file = dds(1, 1, 1, b"\0\0\0\0", &[3, 2, 1, 4]);
        assert_eq!(parse_dds(&file).unwrap().mips[0], [1, 2, 3, 4]);
        for length in 0..file.len() {
            assert!(parse_dds(&file[..length]).is_err());
        }
        assert!(parse_dds(&dds(1 << 20, 4, 1, b"DXT1", &[])).is_err());
    }

    #[test]
    fn missing_small_levels_are_tolerated_and_shrink_drops_large_ones() {
        let mut image = parse_dds(&dds(8, 8, 4, b"DXT1", &[0; 32 + 8])).unwrap();
        assert_eq!(image.mips.len(), 2);
        image.shrink(4);
        assert_eq!((image.width, image.mips.len()), (4, 1));
        image.shrink(1);
        assert_eq!(image.width, 4);
    }

    #[test]
    fn tga_rows_are_bottom_up() {
        let mut file = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 24, 0];
        file.extend([1, 2, 3, 4, 5, 6]);
        assert_eq!(parse_tga(&file).unwrap().mips[0], [6, 5, 4, 255, 3, 2, 1, 255]);
        assert!(parse_tga(&file[..20]).is_err());
    }
}
