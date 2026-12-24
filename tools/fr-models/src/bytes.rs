//! Little-endian reading that never trusts a length, and the matching writing.
use crate::{Result, fail, limits};

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        if count > self.0.len() {
            return fail("the file ends too early");
        }
        let (head, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("take gives N bytes"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    /// A count of things, at most `most`.
    pub fn count(&mut self, most: usize, what: &str) -> Result<usize> {
        let count = self.u32()? as usize;
        if count <= most { Ok(count) } else { fail(format!("too many {what}: {count}, the most is {most}")) }
    }

    /// Finite numbers no larger than any place in a model.
    pub fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.array().map(f32::from_le_bytes)?;
            if !v.is_finite() || v.abs() > limits::SIZE {
                return fail("a number is out of range");
            }
        }
        Ok(out)
    }

    pub fn expect(&mut self, want: &[u8], what: &str) -> Result<()> {
        if self.take(want.len())? == want { Ok(()) } else { fail(format!("not a {what} this tool knows")) }
    }
}

pub fn u32s(out: &mut Vec<u8>, values: impl IntoIterator<Item = u32>) {
    values.into_iter().for_each(|v| out.extend(v.to_le_bytes()));
}

pub fn f32s<'a>(out: &mut Vec<u8>, values: impl IntoIterator<Item = &'a f32>) {
    // -0.0 and 0.0 are the same place; one spelling keeps the bytes the same.
    values.into_iter().for_each(|v| out.extend((v + 0.0).to_le_bytes()));
}
