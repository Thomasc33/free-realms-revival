//! `.dsk`: joints with their names, parents and resting places.
use crate::{
    Result,
    bytes::{Reader, f32s, u32s},
    fail, limits, word,
};

/// Three rows that turn, then one that moves. A point `p` goes to `p * rows + move`.
pub type Place = [[f32; 3]; 4];
pub const REST: Place = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    /// Parents come before their children.
    pub parent: Option<usize>,
    /// From the parent.
    pub local: Place,
}

const NONE: u16 = u16::MAX;

fn valid(joints: &[Joint]) -> Result<()> {
    if joints.is_empty() || joints.len() > limits::JOINTS {
        return fail(format!("a skeleton takes 1 to {} joints", limits::JOINTS));
    }
    for (i, joint) in joints.iter().enumerate() {
        word(&joint.name)?;
        if joints[..i].iter().any(|other| other.name.eq_ignore_ascii_case(&joint.name)) {
            return fail(format!("two joints are called {}", joint.name));
        }
        if (i == 0) != joint.parent.is_none() || joint.parent.is_some_and(|p| p >= i) {
            return fail("a skeleton has one root, and parents come first");
        }
    }
    Ok(())
}

pub fn read(bytes: &[u8]) -> Result<Vec<Joint>> {
    let mut r = Reader(bytes);
    r.expect(b"DSKE\x02\0\0\0", "skeleton")?;
    let size = r.count(limits::JOINTS * (limits::NAME + 1), "name letters")?;
    let names = r.take(size)?;
    let count = r.count(limits::JOINTS, "joints")?;
    let mut joints = Vec::new();
    for _ in 0..count {
        let name = names.get(r.u32()? as usize..).unwrap_or_default().split(|&b| b == 0).next().unwrap_or_default();
        let name = String::from_utf8_lossy(name).into_owned();
        let (parent, _first_child) = (r.u16()?, r.u16()?);
        joints.push(Joint { name, parent: (parent != NONE).then_some(parent.into()), local: REST });
    }
    for joint in &mut joints {
        joint.local = [r.floats()?, r.floats()?, r.floats()?, r.floats()?];
    }
    valid(&joints)?;
    Ok(joints)
}

pub fn write(joints: &[Joint]) -> Result<Vec<u8>> {
    valid(joints)?;
    let mut out = b"DSKE\x02\0\0\0".to_vec();
    u32s(&mut out, [joints.iter().map(|j| j.name.len() as u32 + 1).sum()]);
    joints.iter().for_each(|j| out.extend(j.name.bytes().chain([0])));
    u32s(&mut out, [joints.len() as u32]);
    let mut at = 0;
    for (i, joint) in joints.iter().enumerate() {
        u32s(&mut out, [at]);
        at += joint.name.len() as u32 + 1;
        let child = joints.iter().position(|j| j.parent == Some(i));
        for index in [joint.parent, child] {
            out.extend(index.map_or(NONE, |i| i as u16).to_le_bytes());
        }
    }
    joints.iter().for_each(|j| f32s(&mut out, j.local.as_flattened()));
    Ok(out)
}

/// `a`, then `b`.
pub fn then(a: &Place, b: &Place) -> Place {
    let mut out = [[0.0; 3]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum::<f32>() + if i == 3 { b[3][j] } else { 0.0 };
        }
    }
    out
}

/// The way back. Joints only turn and move, so the turn's rows and columns swap.
pub fn back(p: &Place) -> Place {
    let mut out = [[0.0; 3]; 4];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = p[j][i];
        }
    }
    for j in 0..3 {
        out[3][j] = -(0..3).map(|k| p[3][k] * p[j][k]).sum::<f32>();
    }
    out
}

/// Every joint's resting place in the model.
pub fn world(joints: &[Joint]) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for joint in joints {
        let place = joint.parent.map_or(joint.local, |p| then(&joint.local, &out[p]));
        out.push(place);
    }
    out
}
