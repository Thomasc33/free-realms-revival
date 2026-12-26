//! Scaleform `.gfx` to plain SWF, in memory. A `.gfx` is a SWF whose signature is `CFX`/`GFX` and
//! whose bitmaps were moved to DDS files and whose words are names from the language files. Everything
//! else is ordinary Flash.
use crate::glue;
use fr_assets::{Error, Image, Result, dds::parse_dds};

/// Tags Scaleform's exporter adds. It keeps the gradients themselves in the shapes, so its
/// prepared gradient textures can be dropped.
const EXPORTER_INFO: u16 = 1000;
const EXTERNAL_IMAGE: u16 = 1001;
const GRADIENT_MAP: u16 = 1003;
const FILE_ATTRIBUTES: u16 = 69;
const DO_INIT_ACTION: u16 = 59;
const DO_ACTION: u16 = 12;
const DEFINE_SPRITE: u16 = 39;
const DEFINE_TEXT_FIELD: u16 = 37;
const END: u16 = 0;
/// The script instruction that lists a script's constants.
const CONSTANTS: u8 = 0x88;
/// What a movie writes in front of the name of a text.
const NAMED: &[u8] = b"S##";
const LOSSLESS_2: u16 = 36;
/// (R) No movie of the game unpacks to more than about 7 MB.
const MAX_MOVIE: usize = 64 << 20;
const MAX_IMAGE_SIDE: u16 = 4096;
/// (R) With its pictures. The largest, `carddestroyfreeze.gfx`, has 114 MB; the largest game 49.
const MAX_CONVERTED: usize = 160 << 20;

/// Where a converted movie's pictures and words come from.
pub struct Sources<'a> {
    /// A DDS file by name. A missing one becomes a clear bitmap, as in the original client.
    pub image: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// The player's language for a text name, such as `Main_Menu` where a movie has `S##Main_Menu`.
    pub text: &'a dyn Fn(&str) -> Option<String>,
}

/// Rewrite a movie as an uncompressed SWF. `root` adds the functions the bridge calls.
pub fn to_swf(movie: &[u8], root: bool, sources: &Sources) -> Result<Vec<u8>> {
    let short = || Error::Truncated("movie");
    let head = movie.first_chunk::<8>().ok_or_else(short)?;
    let body = match &head[..3] {
        b"CFX" | b"CWS" => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&movie[8..], MAX_MOVIE)
            .map_err(|_| Error::Unsupported("movie compression"))?,
        b"GFX" | b"FWS" => movie[8..].to_vec(),
        _ => return Err(Error::Unsupported("movie")),
    };
    let mut head = vec![b'F', b'W', b'S', head[3], 0, 0, 0, 0];
    // The stage rectangle has four fields of `bits` bits behind a 5-bit count; then rate, frames.
    let bits = usize::from(*body.first().ok_or_else(short)? >> 3);
    let mut tags = body.split_at_checked((5 + 4 * bits).div_ceil(8) + 4).ok_or_else(short)?;
    // At once: a buffer that grows leaves its earlier halves behind, and the system keeps them.
    let mut out = Vec::with_capacity((body.len() * 9 / 8 + pictures(tags.1) + 4096).min(MAX_CONVERTED));
    out.append(&mut head);
    out.extend(tags.0);
    if root {
        // `FileAttributes` has to stay first.
        let mut rest = tags.1;
        if let Some((FILE_ATTRIBUTES, data)) = next_tag(&mut rest)? {
            tag(&mut out, FILE_ATTRIBUTES, data);
            tags.1 = rest;
        }
        // Runs before every other script. It belongs to no sprite.
        tag(&mut out, DO_INIT_ACTION, &[&u16::MAX.to_le_bytes()[..], &glue::actions()].concat());
    }
    convert_tags(tags.1, &mut out, sources, false)?;
    let length = out.len() as u32;
    out[4..8].copy_from_slice(&length.to_le_bytes());
    Ok(out)
}

/// The bytes that the external images will have.
fn pictures(mut tags: &[u8]) -> usize {
    let mut all = 0;
    while let Ok(Some((code, data))) = next_tag(&mut tags) {
        if let (EXTERNAL_IMAGE, &[_, _, _, _, w0, w1, h0, h1, ..]) = (code, data) {
            let pixels = usize::from(u16::from_le_bytes([w0, w1])) * usize::from(u16::from_le_bytes([h0, h1]));
            all += pixels * 4 + pixels / 3000 + 64;
        }
    }
    all
}

/// Take one tag off the front. None at the end of the file.
fn next_tag<'a>(tags: &mut &'a [u8]) -> Result<Option<(u16, &'a [u8])>> {
    let short = || Error::Truncated("movie");
    if tags.is_empty() {
        return Ok(None);
    }
    let (word, mut rest) = tags.split_first_chunk().ok_or_else(short)?;
    let word = u16::from_le_bytes(*word);
    let mut length = usize::from(word & 63);
    if length == 63 {
        let (long, after) = rest.split_first_chunk().ok_or_else(short)?;
        (length, rest) = (u32::from_le_bytes(*long) as usize, after);
    }
    let (data, rest) = rest.split_at_checked(length).ok_or_else(short)?;
    *tags = rest;
    Ok(Some((word >> 6, data)))
}

fn convert_tags(mut tags: &[u8], out: &mut Vec<u8>, sources: &Sources, in_sprite: bool) -> Result<()> {
    while let Some((code, data)) = next_tag(&mut tags)? {
        let named = data.windows(NAMED.len()).any(|w| w == NAMED);
        match code {
            EXPORTER_INFO | GRADIENT_MAP => {}
            EXTERNAL_IMAGE => tag(out, LOSSLESS_2, &bitmap(data, sources.image)?),
            // The format forbids it, none of the game's has one, and Ruffle follows them until the stack ends.
            DEFINE_SPRITE if in_sprite => return Err(Error::Unsupported("sprite in a sprite")),
            DEFINE_SPRITE if data.len() > 4 => {
                let mut sprite = data[..4].to_vec();
                convert_tags(&data[4..], &mut sprite, sources, true)?;
                tag(out, code, &sprite);
            }
            DO_ACTION if named => tag(out, code, &words_in_script(data, sources.text)),
            DO_INIT_ACTION if named && data.len() > 2 => {
                tag(out, code, &[&data[..2], &words_in_script(&data[2..], sources.text)].concat());
            }
            // The text is the last field.
            DEFINE_TEXT_FIELD if named => tag(out, code, &words(data, sources.text)),
            _ => tag(out, code, data),
        }
        if out.len() > MAX_CONVERTED {
            return Err(Error::Limit("movie"));
        }
        if code == END {
            break;
        }
    }
    Ok(())
}

/// Replace every `S##Name` the player's language has.
fn words(bytes: &[u8], text: &dyn Fn(&str) -> Option<String>) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest.windows(NAMED.len()).position(|w| w == NAMED) {
        let name = &rest[at + NAMED.len()..];
        let end = name.iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'_').unwrap_or(name.len());
        out.extend(&rest[..at]);
        match std::str::from_utf8(&name[..end]).ok().and_then(text) {
            Some(text) => out.extend(text.bytes().filter(|c| *c != 0)),
            None => out.extend(&rest[at..at + NAMED.len() + end]),
        }
        rest = &name[end..];
    }
    out.extend(rest);
    out
}

/// The same in a script's constants. They come first, so no jump crosses a changed length.
fn words_in_script(script: &[u8], text: &dyn Fn(&str) -> Option<String>) -> Vec<u8> {
    let constants = match script {
        [CONSTANTS, low, high, rest @ ..] => rest.split_at_checked(u16::from_le_bytes([*low, *high]).into()),
        _ => None,
    };
    let Some((constants, rest)) = constants else { return script.to_vec() };
    let constants = words(constants, text);
    let Ok(length) = u16::try_from(constants.len()) else { return script.to_vec() };
    [&[CONSTANTS][..], &length.to_le_bytes(), &constants, rest].concat()
}

fn tag(out: &mut Vec<u8>, code: u16, data: &[u8]) {
    out.extend((code << 6 | 63).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
}

/// `DefineExternalImage` (id, format, width, height, export name, file name) as a lossless bitmap.
fn bitmap(data: &[u8], image: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<u8>> {
    let short = Error::Truncated("external image");
    let field = |i: usize| data.get(2 * i..2 * i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let (Some(id), Some(width), Some(height)) = (field(0), field(2), field(3)) else {
        return Err(short);
    };
    if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return Err(Error::Limit("external image"));
    }
    let name = data
        .get(8)
        .and_then(|&export| data.get(9 + usize::from(export)..))
        .and_then(|rest| rest.get(1..1 + usize::from(*rest.first()?)))
        .ok_or(short)?;
    let (w, h) = (u32::from(width), u32::from(height));
    let mut pixels = match image(&String::from_utf8_lossy(name)).map(|bytes| parse_dds(&bytes)) {
        // The exporter rounded the textures to powers of two; the shapes expect the first size.
        Some(Ok(dds)) => resize(&dds, w, h),
        _ => vec![0; w as usize * h as usize * 4],
    };
    // To ARGB, multiplied by alpha.
    for p in pixels.as_chunks_mut::<4>().0 {
        let by_alpha = |c: u8| (u16::from(c) * u16::from(p[3]) / 255) as u8;
        *p = [p[3], by_alpha(p[0]), by_alpha(p[1]), by_alpha(p[2])];
    }
    let mut out = Vec::new();
    out.extend(id.to_le_bytes());
    out.push(5);
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    zlib_stored(&pixels, &mut out);
    Ok(out)
}

/// A zlib stream that packs nothing (RFC 1950 and 1951): a movie's pictures are read once, at once,
/// and the packer took most of the conversion's time even for that.
fn zlib_stored(data: &[u8], out: &mut Vec<u8>) {
    out.reserve(data.len() + data.len() / 0xffff * 5 + 11);
    out.extend([0x78, 0x01]);
    let mut blocks = data.chunks(0xffff).peekable();
    while let Some(block) = blocks.next() {
        let length = block.len() as u16;
        out.push(blocks.peek().is_none().into());
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(block);
    }
    if data.is_empty() {
        out.extend([1, 0, 0, 0xff, 0xff]);
    }
    // Adler-32. The sums of 5552 bytes fit into 32 bits.
    let (mut a, mut b) = (1u32, 0u32);
    for bytes in data.chunks(5552) {
        for &byte in bytes {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    out.extend((b << 16 | a).to_be_bytes());
}

/// The largest level as RGBA8 with straight alpha, resampled bilinearly.
fn resize(image: &Image, width: u32, height: u32) -> Vec<u8> {
    let source = image.to_rgba().mips.swap_remove(0);
    if (image.width, image.height) == (width, height) {
        return source;
    }
    let (sw, sh) = (image.width as usize, image.height as usize);
    // The two source texels around each target texel, and the weight of the second in 1/256.
    let steps = |to: u32, from: usize| -> Vec<(usize, usize, u32)> {
        (0..to)
            .map(|i| {
                let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.0);
                let low = (at as usize).min(from - 1);
                (low, (low + 1).min(from - 1), (at.fract() * 256.0) as u32)
            })
            .collect()
    };
    let columns = steps(width, sw);
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for (y0, y1, fy) in steps(height, sh) {
        let (top, bottom) = (&source[y0 * sw * 4..][..sw * 4], &source[y1 * sw * 4..][..sw * 4]);
        for &(x0, x1, fx) in &columns {
            let mix = |row: &[u8]| {
                let (left, right) = (&row[x0 * 4..][..4], &row[x1 * 4..][..4]);
                [0, 1, 2, 3].map(|c| u32::from(left[c]) * (256 - fx) + u32::from(right[c]) * fx)
            };
            let (top, bottom) = (mix(top), mix(bottom));
            out.extend([0, 1, 2, 3].map(|c| ((top[c] * (256 - fy) + bottom[c] * fy) >> 16) as u8));
        }
    }
    out
}

/// A DDS the game loads by `img://` name, as the PNG that a Flash player can load.
pub fn dds_to_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let image = parse_dds(bytes)?;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&image.to_rgba().mips[0]))
        .map_err(|_| Error::Unsupported("PNG"))?;
    Ok(out)
}
