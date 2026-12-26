//! The adaptive arithmetic coder + LZ scheme of `.gr2` sections marked format 2.
//!
//! Ported from nwn2mdk's `gr2_decompress.cpp` (Apache-2.0), itself derived from xoreos-tools
//! (berenm's granny decoder), distributed under the Boost Software License 1.0. This port reads
//! zeros past the end of the input, bounds every index, and fails instead of trusting the stream.
use crate::{Error, Result};

const BAD: Error = Error::Invalid("GR2 compressed section");

struct Decoder<'a> {
    numer: u32,
    denom: u32,
    next_denom: u32,
    stream: &'a [u8],
    at: usize,
}

impl<'a> Decoder<'a> {
    fn new(stream: &'a [u8]) -> Self {
        let first = stream.first().copied().unwrap_or(0);
        Self { numer: u32::from(first >> 1), denom: 0x80, next_denom: 0, stream, at: 0 }
    }

    fn decode(&mut self, max: u32) -> u32 {
        while self.denom <= 0x80_0000 {
            let byte = |at: usize| u32::from(self.stream.get(at).copied().unwrap_or(0));
            self.numer = self.numer << 8 | byte(self.at) << 7 & 0x80 | byte(self.at + 1) >> 1;
            self.denom <<= 8;
            self.at += 1;
        }
        self.next_denom = self.denom / max;
        (self.numer / self.next_denom).min(max - 1)
    }

    fn commit(&mut self, max: u32, value: u32, width: u32) {
        self.numer = self.numer.wrapping_sub(self.next_denom.wrapping_mul(value));
        if value + width < max {
            self.denom = self.next_denom.wrapping_mul(width);
        } else {
            self.denom = self.denom.wrapping_sub(self.next_denom.wrapping_mul(value));
        }
        // A real stream never gets here; a zero would stall `decode`.
        self.denom = self.denom.max(1);
    }

    /// `max` is at least 1.
    fn value(&mut self, max: u32) -> u32 {
        let value = self.decode(max);
        self.commit(max, value, 1);
        value
    }
}

const RANGE: u32 = 0x4000;

/// An adaptive table of the values seen so far. Slot 0 is the escape to a new value.
struct Window {
    cap: usize,
    ranges: Vec<u32>,
    values: Vec<u32>,
    weights: Vec<u32>,
    total: u32,
    increase: u32,
    increase_cap: u32,
    range_rebuild: u32,
    weight_rebuild: u32,
}

impl Window {
    fn new(max_value: u32, cap: u32) -> Self {
        let weight_rebuild = (32 * max_value).clamp(256, 15160);
        let increase_cap =
            if max_value > 64 { (2 * max_value).min(weight_rebuild / 2 - 32) } else { 128 };
        Self {
            cap: cap as usize + 1,
            ranges: vec![0, RANGE],
            values: vec![0],
            weights: vec![4],
            total: 4,
            increase: 4,
            increase_cap,
            range_rebuild: 8,
            weight_rebuild,
        }
    }

    fn rebuild_ranges(&mut self) {
        let scale = 8 * RANGE / self.total.max(1);
        let mut start = 0;
        self.ranges.clear();
        for weight in &self.weights {
            self.ranges.push(start);
            start += weight * scale / 8;
        }
        self.ranges.push(RANGE);
        if self.increase > self.increase_cap / 2 {
            self.range_rebuild = self.total + self.increase_cap;
        } else {
            self.increase *= 2;
            self.range_rebuild = self.total + self.increase;
        }
    }

    fn rebuild_weights(&mut self) {
        self.weights.iter_mut().for_each(|w| *w /= 2);
        self.total = self.weights.iter().sum();
        let mut i = 1;
        while i < self.weights.len() {
            if self.weights[i] == 0 {
                self.weights.swap_remove(i);
                self.values.swap_remove(i);
            } else {
                i += 1;
            }
        }
        // The first of the heaviest values moves to the end.
        let last = self.weights.len() - 1;
        if let Some(i) = (1..=last).rev().max_by_key(|&i| self.weights[i]) {
            self.weights.swap(i, last);
            self.values.swap(i, last);
        }
        if self.weights.len() < self.cap && self.weights[0] == 0 {
            self.weights[0] = 1;
            self.total += 1;
        }
    }

    /// The next value; a new one is read with `max` choices.
    fn next(&mut self, dec: &mut Decoder, max: u32) -> u32 {
        if self.total >= self.range_rebuild {
            if self.range_rebuild >= self.weight_rebuild {
                self.rebuild_weights();
            }
            self.rebuild_ranges();
        }
        let value = dec.decode(RANGE);
        let index = self.ranges.partition_point(|&start| start <= value).max(1) - 1;
        let index = index.min(self.ranges.len() - 2);
        let width = self.ranges[index + 1].saturating_sub(self.ranges[index]).max(1);
        dec.commit(RANGE, self.ranges[index], width);
        self.weights[index] += 1;
        self.total += 1;
        if index > 0 {
            return self.values[index];
        }
        let ranged = self.ranges.len() - 1;
        if self.weights.len() > ranged && dec.value(2) == 1 {
            let index = ranged + dec.value((self.weights.len() - ranged) as u32) as usize;
            self.weights[index] += 2;
            self.total += 2;
            return self.values[index];
        }
        let value = dec.value(max.max(1));
        self.values.push(value);
        self.weights.push(2);
        self.total += 2;
        if self.weights.len() == self.cap {
            self.total -= self.weights[0];
            self.weights[0] = 0;
        }
        value
    }
}

struct Dictionary {
    decoded: u32,
    last_size: usize,
    value_max: u32,
    backref_max: u32,
    low_max: u32,
    low: Window,
    high: Window,
    mid: Vec<Window>,
    literals: Vec<Window>,
    sizes: Vec<Window>,
}

impl Dictionary {
    /// `params` packs `value_max:9 backref_max:23`, `value_count:9 _:10 high_count:13` and four
    /// size counts.
    fn new(params: &[u8]) -> Result<Self> {
        let word = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|i| params[at + i]));
        let (value_max, backref_max) = (word(0) & 0x1ff, word(0) >> 9);
        let (value_count, high_count) = (word(4) & 0x1ff, word(4) >> 19);
        let counts = &params[8..12];
        let low_max = (backref_max + 1).min(4);
        let mid_max = (backref_max / 4 + 1).min(256);
        let high_max = backref_max / 1024 + 1;
        // (R) Animation sections are far below this back-reference distance (4 MB).
        if value_max == 0 || high_max > 4096 {
            return Err(BAD);
        }
        let mut sizes: Vec<Window> =
            (0..64).map(|i| Window::new(64, counts[3 - i / 16].into())).collect();
        sizes.push(Window::new(64, counts[0].into()));
        Ok(Self {
            decoded: 0,
            last_size: 0,
            value_max,
            backref_max,
            low_max,
            low: Window::new(low_max - 1, low_max),
            high: Window::new(high_max - 1, high_count + 1),
            mid: (0..high_max).map(|_| Window::new(mid_max - 1, mid_max)).collect(),
            literals: (0..4).map(|_| Window::new(value_max - 1, value_count)).collect(),
            sizes,
        })
    }

    fn block(&mut self, dec: &mut Decoder, out: &mut Vec<u8>) -> Result<()> {
        self.last_size = self.sizes[self.last_size].next(dec, 65) as usize;
        if self.last_size == 0 {
            let value = self.literals[out.len() % 4].next(dec, self.value_max);
            out.push(value as u8);
            self.decoded += 1;
            return Ok(());
        }
        let size = match self.last_size {
            n @ ..=60 => n + 1,
            n => [128, 192, 256, 512][n - 61],
        };
        let range = self.backref_max.min(self.decoded);
        let low = self.low.next(dec, self.low_max);
        let high = self.high.next(dec, range / 1024 + 1);
        let mid = self.mid.get_mut(high as usize).ok_or(BAD)?.next(dec, (range / 4 + 1).min(256));
        let offset = ((high << 10) + (mid << 2) + low + 1) as usize;
        self.decoded += size as u32;
        let start = out.len().checked_sub(offset).ok_or(BAD)?;
        for i in start..start + size {
            out.push(out[i]);
        }
        Ok(())
    }
}

/// Unpack a section: three streams that end at `stops` (the last is the unpacked size), each with
/// its own dictionary.
pub fn decompress(bytes: &[u8], stops: [usize; 3]) -> Result<Vec<u8>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let (params, stream) = bytes.split_at_checked(36).ok_or(BAD)?;
    let mut dec = Decoder::new(stream);
    let mut out = Vec::new();
    for (i, stop) in stops.into_iter().enumerate() {
        if out.len() >= stop {
            continue;
        }
        let mut dictionary = Dictionary::new(&params[i * 12..][..12])?;
        while out.len() < stop {
            // Past the end the coder reads zeros; a stream this far gone is damaged.
            if dec.at > stream.len() + 64 {
                return Err(BAD);
            }
            dictionary.block(&mut dec, &mut out)?;
        }
    }
    out.truncate(stops[2]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_streams_end_without_a_panic() {
        // A cheap deterministic fuzz: every seed is a different "file".
        for seed in 0u32..400 {
            let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
            let bytes: Vec<u8> = (0..200)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as u8
                })
                .collect();
            let _ = decompress(&bytes, [100, 300, 4000]);
        }
        assert_eq!(decompress(&[], [0; 3]), Ok(vec![]));
        assert_eq!(decompress(&[1; 20], [1, 2, 3]), Err(BAD));
    }
}
