//! World terrain: `.gcnk` chunks (placed objects, mesh, blend mask), `.gck2` (the same chunk's
//! ground baked into one texture) and the ground layers of a `.gzne` zone.
//!
//! The `.gcnk` layout follows the MIT-licensed ForgeLightToolkit (its `FileTypes/Gcnk` readers) by
//! way of this repository's `scripts/world_objects.py` and `restoration/piece_098.rs`. What the
//! mask, the second vertex colour and the UVs mean comes from the client's
//! `runtimeterrain_*_def.fxo` shaders.
//!
//! Axes: x is north, y is up, z is east; the system is right-handed. A chunk is named
//! `<zone>_<z>_<x>` in units of 64 m and covers 256 m.
use crate::{Error, Image, Reader, Result, dds::parse_dds, reader::inflate};

pub const CHUNK_M: f32 = 256.0;
pub const TILE_M: f32 = 64.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    /// An object on a chunk border is in both chunks, under the same id. 0 if the file has none.
    pub id: u32,
    /// An `.adr` actor or an `.agr` actor set.
    pub actor: String,
    pub texture_alias: String,
    pub tint_alias: String,
    pub position: [f32; 3],
    /// Yaw, pitch, roll in radians.
    pub rotation: [f32; 3],
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Baked local lights, added to the light on the ground.
    pub glow: [u8; 4],
    /// Doubled and multiplied with the ground texture.
    pub color: [u8; 4],
    /// Position in the chunk, 0 to 1.
    pub uv: [f32; 2],
    /// Position in the tile, 0 to 1.
    pub tile_uv: [f32; 2],
}

/// A light that shines this far on everything around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub position: [f32; 3],
    pub range: f32,
    /// Its colour times its strength.
    pub color: [f32; 3],
}

/// One 64 m tile: its triangles and the ground layers blended on them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tile {
    pub first_index: usize,
    pub index_count: usize,
    /// Layer ids of the zone's [`Layer`] table. The first is the base; the mask's red, alpha,
    /// green and blue blend in the others, in that order.
    pub layers: Vec<u32>,
    /// Its column (x) and row (z) in the world, in tiles.
    pub at: [i32; 2],
    /// The row of the client's `ObjectTerrainData.xml` that holds here: which sky, among others. 0 for none.
    pub region: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chunk {
    pub objects: Vec<Object>,
    pub lamps: Vec<Lamp>,
    pub tiles: Vec<Tile>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Blend mask as RGBA8, `mask_size` texels square.
    pub mask: Vec<u8>,
    pub mask_size: u32,
}

fn object(r: &mut Reader, version: u32) -> Result<Object> {
    r.u32()?;
    let (actor, _) = (r.string()?.to_lowercase(), r.string()?);
    let [x, y, z, _] = r.floats()?;
    let [yaw, pitch, roll, _] = r.floats()?;
    let scale = r.f32()?;
    let (mut texture_alias, mut tint_alias) = (String::new(), String::new());
    if version >= 6 {
        (texture_alias, tint_alias) = (r.string()?, r.string()?);
        if !tint_alias.is_empty() {
            r.take(16)?;
        }
    }
    r.take(4)?;
    let mut id = 0;
    match version {
        5.. => id = r.u32()?,
        3..=4 => drop(r.string()?),
        _ => {}
    }
    r.u32()?;
    if version > 2 {
        for _ in 0..r.count(4)? {
            let words = r.count(4)?;
            r.take(words * 4)?;
        }
    }
    Ok(Object { id, actor, texture_alias, tint_alias, position: [x, y, z], rotation: [yaw, pitch, roll], scale })
}

pub fn parse_chunk(bytes: &[u8]) -> Result<Chunk> {
    let mut r = Reader::new(bytes, "GCNK");
    r.magic(b"GCNK")?;
    let version = r.u32()?;
    if !(2..=6).contains(&version) {
        return Err(Error::Version("GCNK", version));
    }
    let raw = r.u32()? as usize;
    let size = r.count(1)?;
    let body = inflate(r.take(size)?, raw, "GCNK")?;
    let mut r = Reader::new(&body, "GCNK");
    let mut chunk = Chunk::default();
    for _ in 0..r.count(60)? {
        let (z, x) = (r.i32()?, r.i32()?);
        r.take(4)?;
        let region = r.u32()?;
        r.take(8)?;
        if r.i32()? > 0 {
            r.take(16)?;
        }
        r.take(4)?;
        let layers = (0..r.count(4)?).map(|_| r.u32()).collect::<Result<_>>()?;
        chunk.tiles.push(Tile { layers, at: [x, z], region, ..Tile::default() });
        for _ in 0..r.count(50)? {
            chunk.objects.push(object(&mut r, version)?);
        }
        for _ in 0..r.count(31)? {
            (r.string()?, r.string()?, r.take(1)?); // the names of the lamp and its colour; its kind
            let ([x, y, z, _], range, strength) = (r.floats()?, r.f32()?, r.f32()?);
            let color = r.take(4)?; // alpha first
            let color = [color[1], color[2], color[3]].map(|part| f32::from(part) / 255.0 * strength);
            let lamp = Lamp { position: [x, y, z], range, color };
            if [x, y, z, range, strength].iter().all(|v| v.is_finite()) && range > 0.0 {
                chunk.lamps.push(lamp);
            }
        }
        for _ in 0..r.count(54)? {
            (r.string()?, r.u32()?, r.string()?); // areas
            r.take(16 + 16 + 4 + 12)?;
        }
        for _ in 0..r.count(37)? {
            r.string()?; // groups
            r.take(16 + 16 + 4)?;
        }
        r.take(8)?;
    }
    // One batch per tile, in tile order, each with its own vertex base.
    let batches = (0..r.count(16)?)
        .map(|_| Ok([r.u32()?, r.u32()?, r.u32()?, r.u32()?].map(|v| v as usize)))
        .collect::<Result<Vec<_>>>()?;
    let channels = r.u32()?;
    if channels != 0 {
        let size = r.u32()?;
        if size > 4096 {
            return Err(Error::Limit("GCNK mask"));
        }
        // 4 bits per channel, lowest first: blue, green, red and alpha; or red and alpha; or red.
        let texels = size as usize * size as usize;
        let data = r.take(match channels {
            4 => texels * 2,
            2 => texels,
            1 => texels.div_ceil(2),
            _ => return Err(Error::Unsupported("GCNK mask")),
        })?;
        chunk.mask_size = size;
        chunk.mask = (0..texels)
            .flat_map(|i| {
                let t = match channels {
                    4 => [data[2 * i + 1] & 15, data[2 * i] >> 4, data[2 * i] & 15, data[2 * i + 1] >> 4],
                    2 => [data[i] & 15, 0, 0, data[i] >> 4],
                    _ => [data[i / 2] >> (4 * (i % 2)) & 15, 0, 0, 0],
                };
                t.map(|v| v * 17)
            })
            .collect();
    }
    let indices = (0..r.count(2)?).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
    for _ in 0..r.count(32)? {
        let position = r.floats()?;
        let n = r.take(4)?;
        let (g, c) = (r.take(4)?, r.take(4)?);
        let uv = [r.u16()?, r.u16()?, r.u16()?, r.u16()?].map(f32::from);
        chunk.vertices.push(Vertex {
            position,
            // D3DCOLOR order: x is the third byte.
            normal: [n[2], n[1], n[0]].map(|v| f32::from(v) / 127.5 - 1.0),
            glow: [g[2], g[1], g[0], g[3]],
            color: [c[2], c[1], c[0], c[3]],
            uv: [uv[0] / 1024.0, uv[1] / 1024.0],
            tile_uv: [uv[2] / 256.0, uv[3] / 256.0],
        });
    }
    // Batches do not share indices, so together they have no more than there are.
    let total = batches.iter().fold(0usize, |sum, batch| sum.saturating_add(batch[1]));
    if total > indices.len() {
        return Err(Error::Invalid("GCNK batch"));
    }
    for (i, [first, count, base, _]) in batches.into_iter().enumerate() {
        let batch = first.checked_add(count).and_then(|end| indices.get(first..end));
        let first_index = chunk.indices.len();
        for &index in batch.ok_or(Error::Invalid("GCNK batch"))? {
            let index = base.saturating_add(index.into());
            if index >= chunk.vertices.len() {
                return Err(Error::Invalid("GCNK index"));
            }
            chunk.indices.push(index as u32);
        }
        if chunk.tiles.len() <= i {
            chunk.tiles.push(Tile::default());
        }
        (chunk.tiles[i].first_index, chunk.tiles[i].index_count) = (first_index, count);
    }
    Ok(chunk)
}

/// Read a `.gck2`: the ground of one chunk as a single texture, upside down against
/// [`Vertex::uv`].
pub fn parse_baked(bytes: &[u8]) -> Result<Image> {
    let mut r = Reader::new(bytes, "GCK2");
    r.magic(b"GCK2")?;
    match r.u32()? {
        1 => {}
        version => return Err(Error::Version("GCK2", version)),
    }
    r.u32()?; // side
    let raw = r.u32()? as usize;
    let size = r.count(1)?;
    parse_dds(&inflate(r.take(size)?, raw, "GCK2")?)
}

/// A ground layer of a zone.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: u32,
    pub texture: String,
    /// Repeats across a 64 m tile.
    pub repeat: f32,
}

/// The ground layers of a `.gzne` zone. The rest of the file (flora, chunk list) is not read.
pub fn parse_layers(bytes: &[u8]) -> Result<Vec<Layer>> {
    let mut r = Reader::new(bytes, "GZNE");
    r.magic(b"GZNE")?;
    match r.u32()? {
        2 => r.take(36)?,
        3 => r.take(40)?,
        version => return Err(Error::Version("GZNE", version)),
    };
    let mut layers = Vec::new();
    for _ in 0..r.count(14)? {
        let id = r.u32()?;
        r.string()?;
        layers.push(Layer { id, texture: r.string()?, repeat: r.u32()? as f32 });
        for _ in 0..r.count(14)? {
            r.take(13)?; // density, scales, alpha
            r.string()?;
        }
    }
    Ok(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(out: &mut Vec<u8>, words: &[u32]) {
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    }

    fn body(index: u16) -> Vec<u8> {
        let mut b = Vec::new();
        words(&mut b, &[1, 7, -3i32 as u32, 0, 12, 0, 0, 0, 0, 2, 5, 9, 1, 0]);
        b.extend(b"Tree.adr\0\0");
        for f in [1.0f32, 2.0, 3.0, 1.0, 0.5, 0.0, 0.0, 0.0, 2.0] {
            b.extend(f.to_le_bytes());
        }
        b.extend(b"\0\0");
        words(&mut b, &[0, 77, 0, 0, 1]);
        b.extend(b"lamp\0Fire\0\0");
        for f in [4.0f32, 5.0, 6.0, 1.0, 20.0, 0.5] {
            b.extend(f.to_le_bytes());
        }
        b.extend([255, 255, 0, 51]);
        words(&mut b, &[0, 0, 0, 0]);
        words(&mut b, &[1, 0, 3, 1, 1, 4, 1]);
        b.extend([0x21, 0x43]); // blue 1, green 2, red 3, alpha 4
        words(&mut b, &[3]);
        for i in [0, 0, index] {
            b.extend(i.to_le_bytes());
        }
        words(&mut b, &[2]);
        for _ in 0..2 {
            words(&mut b, &[0; 3]);
            b.extend([0, 255, 0, 0, 1, 2, 3, 0, 128, 128, 128, 0, 0, 4, 0, 2, 0, 1, 128, 0]);
        }
        b
    }

    fn file(body: &[u8]) -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(body, 6);
        let mut out = b"GCNK".to_vec();
        words(&mut out, &[6, body.len() as u32, packed.len() as u32]);
        out.extend(packed);
        out
    }

    #[test]
    fn a_chunk_reads_objects_layers_mask_and_mesh() {
        let chunk = parse_chunk(&file(&body(0))).unwrap();
        let object = &chunk.objects[0];
        assert_eq!((object.actor.as_str(), object.position, object.scale), ("tree.adr", [1.0, 2.0, 3.0], 2.0));
        assert_eq!(object.id, 77);
        assert_eq!(chunk.lamps, [Lamp { position: [4.0, 5.0, 6.0], range: 20.0, color: [0.5, 0.0, 0.1] }]);
        assert_eq!(chunk.tiles, [Tile { first_index: 0, index_count: 3, layers: vec![5, 9], at: [-3, 7], region: 12 }]);
        assert_eq!(chunk.mask, [51, 34, 17, 68]);
        assert_eq!(chunk.indices, [1, 1, 1], "indices are rebased");
        let v = chunk.vertices[0];
        assert_eq!((v.normal[1], v.glow, v.uv, v.tile_uv), (1.0, [3, 2, 1, 0], [1.0, 0.5], [1.0, 0.5]));
    }

    #[test]
    fn damage_is_an_error() {
        assert_eq!(parse_chunk(&file(&body(9))), Err(Error::Invalid("GCNK index")));
        let good = body(0);
        for length in 0..good.len() {
            assert!(parse_chunk(&file(&good[..length])).is_err(), "{length}");
        }
        assert!(parse_chunk(b"hello").is_err());
    }

    #[test]
    fn zone_layers_skip_their_flora() {
        let mut b = b"GZNE".to_vec();
        words(&mut b, &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 4]);
        b.extend(b"Dirt\0dirt.dds\0");
        words(&mut b, &[8, 1, 0, 0, 0]);
        b.extend(b"\x80flora\0");
        words(&mut b, &[5]);
        b.extend(b"Sand\0sand.dds\0");
        words(&mut b, &[7, 0]);
        let layers = parse_layers(&b).unwrap();
        assert_eq!(layers[1], Layer { id: 5, texture: "sand.dds".into(), repeat: 7.0 });
        assert!(parse_layers(&b[..b.len() - 1]).is_err());
    }

    #[test]
    fn batches_that_share_their_indices_are_an_error() {
        let (batches, indices) = (20_000, 200_000);
        let mut b = Vec::new();
        words(&mut b, &[0, batches]);
        for _ in 0..batches {
            words(&mut b, &[0, indices, 0, 0]);
        }
        words(&mut b, &[0, indices]);
        b.resize(b.len() + indices as usize * 2, 0);
        words(&mut b, &[1]);
        b.extend([0; 32]);
        assert_eq!(parse_chunk(&file(&b)).err(), Some(Error::Invalid("GCNK batch")));
    }
}
