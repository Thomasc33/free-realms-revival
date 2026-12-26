//! Bounds-checked little-endian reading. Every length comes from an untrusted file, so nothing
//! here indexes or allocates before checking it against the bytes that are really there.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file ends inside the named structure.
    Truncated(&'static str),
    BadMagic(&'static str),
    Version(&'static str, u32),
    /// A layout we have not decoded.
    Unsupported(&'static str),
    /// A count beyond any real asset.
    Limit(&'static str),
    /// Values that contradict one another.
    Invalid(&'static str),
    Missing(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated(what) => write!(f, "truncated {what}"),
            Error::BadMagic(what) => write!(f, "not a {what} file"),
            Error::Version(what, version) => write!(f, "unsupported {what} version {version}"),
            Error::Unsupported(what) => write!(f, "unsupported {what}"),
            Error::Limit(what) => write!(f, "{what} is out of range"),
            Error::Invalid(what) => write!(f, "invalid {what}"),
            Error::Missing(name) => write!(f, "{name} is not in the packs"),
            Error::Io(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    /// What is being read, for errors.
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], what: &'static str) -> Self {
        Self { data, pos: 0, what }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let rest = &self.data[self.pos..];
        let bytes = rest.get(..count).ok_or(Error::Truncated(self.what))?;
        self.pos += count;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub fn magic(&mut self, magic: &[u8]) -> Result<()> {
        match self.take(magic.len()) {
            Ok(bytes) if bytes == magic => Ok(()),
            _ => Err(Error::BadMagic(self.what)),
        }
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u32_be(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    /// A finite float: a NaN must not reach the renderer or the walk code.
    pub fn f32(&mut self) -> Result<f32> {
        let value = f32::from_le_bytes(self.array()?);
        if value.is_finite() { Ok(value) } else { Err(Error::Invalid(self.what)) }
    }

    pub fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for value in &mut out {
            *value = self.f32()?;
        }
        Ok(out)
    }

    /// A count of records of at least `size` bytes each, so it can never ask for more memory than
    /// a small multiple of the file.
    pub fn count(&mut self, size: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        if count.checked_mul(size.max(1)).is_none_or(|bytes| bytes > self.remaining()) {
            return Err(Error::Limit(self.what));
        }
        Ok(count)
    }

    /// A NUL-terminated Latin-1 string.
    pub fn string(&mut self) -> Result<String> {
        let rest = &self.data[self.pos..];
        let end = rest.iter().position(|&b| b == 0).ok_or(Error::Truncated(self.what))?;
        self.pos += end + 1;
        Ok(latin1(&rest[..end]))
    }
}

pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Inflate a zlib stream that says it is `raw` bytes long.
pub fn inflate(bytes: &[u8], raw: usize, what: &'static str) -> Result<Vec<u8>> {
    /// (R) The largest real chunk is about 2 MB.
    const LIMIT: usize = 64 << 20;
    if raw > LIMIT {
        return Err(Error::Limit(what));
    }
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, raw)
        .map_err(|_| Error::Invalid(what))?;
    if out.len() == raw { Ok(out) } else { Err(Error::Invalid(what)) }
}

/// The client's name hash (Jenkins one-at-a-time over signed 32-bit words). Materials and their
/// parameters hash the name as written; textures and bones hash it in upper case.
pub fn name_hash(name: &str) -> u32 {
    let mut h: i32 = 0;
    for c in name.bytes() {
        h = h.wrapping_add(i32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_file_is_an_error_not_a_panic() {
        let mut r = Reader::new(&[1, 2, 3], "test");
        assert_eq!(r.u32(), Err(Error::Truncated("test")));
        assert_eq!(r.u16(), Ok(0x0201));
        assert_eq!(r.string(), Err(Error::Truncated("test")));
        assert_eq!(r.take(usize::MAX), Err(Error::Truncated("test")));
    }

    #[test]
    fn a_count_never_exceeds_the_file() {
        let bytes = [255, 255, 255, 127, 0, 0];
        assert_eq!(Reader::new(&bytes, "test").count(4), Err(Error::Limit("test")));
        assert_eq!(Reader::new(&[2, 0, 0, 0, 9, 9], "test").count(1), Ok(2));
    }

    #[test]
    fn non_finite_floats_are_refused() {
        assert!(Reader::new(&f32::NAN.to_le_bytes(), "test").f32().is_err());
    }

    #[test]
    fn the_name_hash_matches_the_client() {
        assert_eq!(name_hash("SimpleRigid"), 0xc60e_e033);
    }

    #[test]
    fn inflate_refuses_a_wrong_length() {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(b"hello", 6);
        assert_eq!(inflate(&packed, 5, "test").unwrap(), b"hello");
        assert!(inflate(&packed, 4, "test").is_err());
        assert!(inflate(&packed, 6, "test").is_err());
    }
}
