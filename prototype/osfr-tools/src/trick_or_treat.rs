//! Trick-or-Treat (Fanbyte FR_Quest:Trick-or-Treat, Tips). Ten marked actors per run.
//! Persist the draw, reactions and receipts together. Bit order is part of the save format.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(crate) const QUEST: u32 = 3_957_217;
pub(crate) const COUNT: u32 = 10;
pub(crate) const ICON: i32 = 237;
const CANDIDATES: [u64; 30] = [
    9_500_000_456, // Brunhilda
    100_000_002_432, // Drake
    9_500_000_478, // Finklestein
    100_000_002_422, // Guard Hardin
    9_500_000_490, // Guard Snapdragon
    9_500_000_496, // Ikee
    100_000_033_430, // Jyn Warbletune
    100_000_002_430, // Pinke
    9_500_000_512, // Pirri
    100_000_002_431, // Pritti
    9_500_000_515, // Pucca De'Flor
    100_000_002_415, // Ribbons
    9_500_000_525, // Rose
    9_500_000_534, // Skelly
    100_000_033_442, // Violet
    100_000_033_447, // Yia
    9_500_000_445, // Baxi Sparkletoes
    9_500_000_448, // Bellis
    9_500_000_458, // Cadie
    9_500_000_466, // Crofti
    9_500_000_467, // Dani
    9_500_000_479, // Finnie
    9_500_000_481, // Flora
    9_500_000_495, // Helga Humbleloaf
    9_000_000_376, // Lavarius Sparksizzle
    9_500_000_511, // Orchid
    9_000_000_164, // Osgood
    100_000_033_428, // Periwinkle
    9_500_000_527, // Ruby
    9_500_000_542, // Vladimir
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreatRun {
    selected: u32,
    scared: u32,
    claimed: u32,
    // A reaccepted quest starts over, but consumed candy is not issued a second time.
    #[serde(default)]
    issued: u32,
}

impl TreatRun {
    fn draw(player: u64, run: u32) -> Self {
        // (R) Stable across abandonment; completing the daily rolls the next assignment.
        let mut order = std::array::from_fn::<_, 30, _>(|i| {
            let mut h = DefaultHasher::new();
            (player, run, CANDIDATES[i]).hash(&mut h);
            (h.finish(), 1u32 << i)
        });
        order.select_nth_unstable(COUNT as usize);
        let selected = order[..COUNT as usize].iter().fold(0, |mask, (_, bit)| mask | bit);
        Self { selected, scared: 0, claimed: 0, issued: 0 }
    }

    /// Actor GUIDs still marked in this player's journal. Never share with a party.
    pub fn targets(&self) -> impl Iterator<Item = u64> + '_ {
        let pending = self.selected & !self.claimed;
        CANDIDATES.iter().enumerate().filter_map(move |(i, &guid)| {
            (pending & (1 << i) != 0).then_some(guid)
        })
    }

    pub(crate) fn contains(&self, guid: u64) -> bool {
        self.pending(guid).is_some()
    }

    fn pending(&self, guid: u64) -> Option<u32> {
        let bit = 1 << CANDIDATES.iter().position(|&id| id == guid)?;
        (self.selected & !self.claimed & bit != 0).then_some(bit)
    }

    pub(super) fn claim(&mut self, guid: u64) -> bool {
        let Some(bit) = self.pending(guid) else { return false };
        if self.scared & bit == 0 { return false; }
        self.claimed |= bit;
        self.issued |= bit;
        true
    }
}

impl QuestState {
    pub(super) fn start_treats(&mut self) {
        if self.treats.is_none() {
            self.treats = Some(TreatRun::draw(self.character_id, self.completions(QUEST)));
        }
    }

    pub(super) fn abandon_treats(&mut self) {
        if let Some(run) = &mut self.treats {
            run.scared = 0;
            run.claimed = 0;
            if run.issued == 0 {
                self.treats = None;
            }
        }
    }

    pub(super) fn restore_treats(&mut self) -> io::Result<()> {
        let active = self.quests.get(&QUEST).filter(|p| p.status == QuestStatus::Active);
        let running = active.is_some();
        // While the quest is unknown here, its assignment waits with it.
        let waiting = self.aside.get(&QUEST);
        let count = active.or(waiting).and_then(|p| p.counts.first()).copied().unwrap_or(0);
        // The count starts again when the quest was changed or switched off, and so do the claims.
        if count == 0 && self.treats.as_ref().is_some_and(|run| run.claimed != 0) {
            self.abandon_treats();
        }
        if let Some(run) = &self.treats {
            if run.selected >> CANDIDATES.len() != 0 || run.selected.count_ones() != COUNT
                || run.scared & !run.selected != 0 || run.claimed & !run.scared != 0
                || run.issued & !run.selected != 0 || run.claimed.count_ones() != count
            {
                return Err(invalid("inconsistent Trick-or-Treat assignment"));
            }
        } else if !running || count == COUNT {
            // A legacy save can already have an earned hand-in with no individual receipts.
            return Ok(());
        } else if count == 0 {
            self.start_treats();
        } else {
            return Err(invalid("missing Trick-or-Treat assignment"));
        }
        Ok(())
    }
}

impl QuestEngine {
    pub(crate) fn treats(&self) -> Option<&TreatRun> {
        self.state.treats.as_ref().filter(|_| {
            self.state.quests.get(&QUEST).is_some_and(|p| p.status == QuestStatus::Active)
                && self.field_objectives_enabled(QUEST)
        })
    }

    pub(crate) fn scare(&mut self, guid: u64) -> bool {
        let Some(run) = &mut self.state.treats else { return false };
        let Some(bit) = run.pending(guid) else { return false };
        if run.scared & bit != 0 { return false; }
        run.scared |= bit;
        self.bump();
        true
    }

    /// Fanbyte FR_Item:{Skeleton,Wraith,Tarantula,Widow}_Candy each list Trick-or-Treat.
    /// L8GVYeD4dKE 1:00 shows a single Tarantula Candy. (R) Equal weights; keep the roll
    /// stable across disconnects and bag-full retries without tying a flavor to a vendor.
    pub(crate) fn treat_candy(&self, actor: u64) -> Option<i32> {
        let run = self.treats()?;
        if run.issued & run.pending(actor)? != 0 { return None; }
        let mut roll = DefaultHasher::new();
        ("candy", self.state.character_id, self.state.completions(QUEST), actor).hash(&mut roll);
        Some(69_845 + (roll.finish() % 4) as i32)
    }

    pub(crate) fn treat_line(&self, actor: u64) -> Option<(bool, i32)> {
        let run = self.treats()?;
        let bit = run.pending(actor)?;
        let scared = run.scared & bit != 0;
        // Global.Text: Bellis, Violet, Drake and Osgood have named dialogue. For the rest
        // use the archive's other trick/treat pair (R); no text is synthesized.
        let (before, after) = match actor {
            9_500_000_448 => (415692, 415696),
            // L8GVYeD4dKE 0:34: Dani uses the same opening as Violet.
            9_500_000_467 | 100_000_033_442 => (415702, 415704),
            100_000_002_432 => (415710, 415716),
            9_000_000_164 => (415771, 415773),
            9_500_000_495 => (415797, 415682),
            100_000_002_430 => (415797, 415686),
            100_000_002_422 => (415797, 415689),
            100_000_033_430 => (415797, 415722),
            9_500_000_445 => (415797, 415725),
            9_500_000_525 => (415797, 415779),
            9_500_000_479 => (415797, 415782),
            _ => (415797, 415799),
        };
        Some((scared, if scared { after } else { before }))
    }
}
