//! What makes a sound a little different each time. Seeded, so a test hears the same thing again.
use crate::tables::{Order, SoundFile};

/// xorshift64*.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    /// 0 up to, not including, 1.
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + self.unit() * (high - low).max(0.0)
    }
}

/// Which file of a list comes next.
#[derive(Debug, Clone, Default)]
pub struct Deck {
    played: Vec<bool>,
    next: usize,
}

impl Deck {
    /// The place in `files` of the next one; `None` when there are none.
    pub fn draw(&mut self, files: &[SoundFile], order: Order, random: &mut Random) -> Option<usize> {
        if files.is_empty() {
            return None;
        }
        if self.played.len() != files.len() || self.played.iter().all(|played| *played) {
            self.played = vec![false; files.len()];
        }
        let chosen = match order {
            Order::InTurn => self.next % files.len(),
            _ => {
                let open = |i: &usize| order == Order::Dice || !self.played[*i];
                let total: f32 = (0..files.len()).filter(open).map(|i| files[i].weight).sum();
                let mut at = random.unit() * total;
                let mut left = (0..files.len()).filter(open);
                let first = left.next()?;
                at -= files[first].weight;
                let mut chosen = first;
                for i in left {
                    if at < 0.0 {
                        break;
                    }
                    (chosen, at) = (i, at - files[i].weight);
                }
                chosen
            }
        };
        self.played[chosen] = true;
        self.next = chosen + 1;
        Some(chosen)
    }
}
