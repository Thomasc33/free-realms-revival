//! `.cdt` collision meshes. The layout is the one `restoration/piece_064.rs` of this repository's
//! server recovered; what follows the triangles is not read.
use crate::{Error, Reader, Result};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Collision {
    /// What it is made of, and whether it is solid at all: the original's switch at 0076be20.
    pub material: u16,
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
}

pub fn parse_collision(bytes: &[u8]) -> Result<Collision> {
    let mut r = Reader::new(bytes, "CDT");
    r.magic(b"CDTA")?;
    match r.u32()? {
        1 => {}
        version => return Err(Error::Version("CDT", version)),
    }
    let material = r.u32()? as u16;
    r.take(8)?;
    let vertices = (0..r.count(12)?).map(|_| r.floats()).collect::<Result<Vec<_>>>()?;
    let triangles =
        (0..r.count(6)?).map(|_| Ok([r.u16()?, r.u16()?, r.u16()?])).collect::<Result<Vec<_>>>()?;
    if triangles.iter().flatten().any(|&i| usize::from(i) >= vertices.len()) {
        return Err(Error::Invalid("CDT index"));
    }
    Ok(Collision { material, vertices, triangles })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(index: u16) -> Vec<u8> {
        let mut b = b"CDTA".to_vec();
        for word in [1u32, 1, 1, 0, 1] {
            b.extend(word.to_le_bytes());
        }
        b.extend([1.0f32, 2.0, 3.0].iter().flat_map(|f| f.to_le_bytes()));
        b.extend(1u32.to_le_bytes());
        b.extend([0, 0, index].iter().flat_map(|i: &u16| i.to_le_bytes()));
        b
    }

    #[test]
    fn a_mesh_reads_and_damage_is_an_error() {
        let good = file(0);
        let mesh = parse_collision(&[&good[..], b"tail"].concat()).unwrap();
        assert_eq!((mesh.material, mesh.vertices, mesh.triangles), (1, vec![[1.0, 2.0, 3.0]], vec![[0; 3]]));
        assert!(parse_collision(&file(1)).is_err());
        for length in 0..good.len() {
            assert!(parse_collision(&good[..length]).is_err(), "{length}");
        }
    }
}
