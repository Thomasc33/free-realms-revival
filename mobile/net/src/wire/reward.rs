//! What the server pays or promises: the client's reward bundle, inside quests, chests and wheels and
//! alone as a message (50/1). Readers `008e7930` and `0103c460`, as `osfr_tools::startup_selfdata`
//! writes them.
use super::{Op, Reader};

/// A reward was paid.
pub const PAID: Op = Op::Byte(50, 1);

/// The most rows and letters a bundle is read with.
const MOST: u32 = 1024;

/// A thing to get. `icon` is an image set, `name` a text id; either may be 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prize {
    pub icon: i32,
    pub name: i32,
    pub count: i32,
    pub item: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reward {
    pub coins: i32,
    /// Job experience.
    pub stars: i32,
    pub icon: i32,
    pub name: i32,
    pub prizes: Vec<Prize>,
}

impl Reward {
    pub fn is_empty(&self) -> bool {
        self.coins <= 0 && self.stars <= 0 && self.prizes.is_empty()
    }

    /// All of it in words: "50 coins, 250 stars, 2 x Turkey Leg".
    pub fn words(&self) -> String {
        let some = |count: i32, what: &str| (count > 0).then(|| format!("{count} {what}"));
        let prizes = self.prizes.iter().filter_map(|prize| {
            let name = crate::text(prize.name)?;
            Some(if prize.count > 1 { format!("{} x {name}", prize.count) } else { name })
        });
        let paid = [some(self.coins, "coins"), some(self.stars, "stars")];
        paid.into_iter().flatten().chain(prizes).collect::<Vec<_>>().join(", ")
    }
}

/// Read a bundle and leave the reader behind it.
pub fn bundle(r: &mut Reader) -> Option<Reward> {
    let paid = r.take(1)?[0] != 0;
    let (coins, stars) = (r.i32()?, r.i32()?);
    // Four words with the kind of reward, the coin factor, two words, two guids.
    r.skip(16 + 4 + 8 + 16)?;
    let (icon, name) = (r.i32()?, r.i32()?);
    let count = r.u32().filter(|count| *count <= MOST)?;
    let mut prizes = Vec::new();
    for _ in 0..count {
        let kind = r.u32()?;
        let hidden = r.take(1)?[0] != 0;
        let icon = r.i32()?;
        r.skip(4)?;
        let (name, count, item) = (r.i32()?, r.i32()?, r.i32()?);
        r.skip(4)?;
        let letters = r.u32().filter(|letters| *letters <= MOST)?;
        r.skip(letters as usize + 5)?;
        // What a kind adds; the others are not known, and nothing after them could be read.
        r.skip(match kind {
            1 if paid => 4,
            1 | 3 | 12 => 0,
            6 | 10 => 4,
            _ => return None,
        })?;
        if !hidden {
            prizes.push(Prize { icon, name, count, item });
        }
    }
    r.skip(4)?;
    Some(Reward { coins, stars, icon, name, prizes })
}

pub fn paid(message: &[u8]) -> Option<Reward> {
    let mut r = Reader(message.get(3..).filter(|_| PAID.matches(message))?);
    bundle(&mut r)
}
