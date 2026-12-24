//! Pick moves from the visible board. No board seeds, forced drops or win injections.
use super::{Board, Type8Run};
use osfr_tools::mining::*;
use std::fmt::Write;

fn colour(v: u16) -> u16 {
    if (500..600).contains(&v) { v - 100 } else { v }
}

impl Board {
    fn positions(&self, points: impl IntoIterator<Item = usize>) -> String {
        let mut list = String::new();
        for p in points {
            write!(list, "{},{},", p % self.spec.width, p / self.spec.width).unwrap();
        }
        list
    }

    pub(super) fn idle(&self, run: &Type8Run) -> Option<String> {
        let cells = self.positions((0..run.idle.len()).filter(|&i| !run.idle[i]));
        (!cells.is_empty()).then(|| format!("OnIdleMsg\t{cells}"))
    }

    fn neighbours(&self, i: usize) -> impl Iterator<Item = usize> {
        let w = self.spec.width;
        [
            i.checked_add(w),
            i.checked_sub(w),
            (i % w + 1 < w).then_some(i + 1),
            (!i.is_multiple_of(w)).then(|| i - 1),
        ]
        .into_iter()
        .flatten()
        .filter(|&p| p < self.spec.shape.len())
    }

    // The client names the tiles selected by its advertised random queue. Dynamite
    // draws one ring at a time; the other powerups draw from its list of tiles, oldest
    // first (`InitRandomTileArray`), and a destruct lists the blockers last.
    fn press(&self, run: &Type8Run, at: usize) -> String {
        let power = run.board[at];
        let mut picks = vec![at];
        let mut pool = Vec::new();
        let mut ring = Vec::new();
        if power != TILE_POWERUP_DYNAMITE {
            pool.extend(run.board.iter().enumerate().filter_map(|(i, &v)| {
                let eligible = match power {
                    TILE_POWERUP_SHUFFLE => v >= TILE_WILDCARD && v != TILE_BLOCKER,
                    TILE_POWERUP_DESTRUCT if v == TILE_BLOCKER => true,
                    _ => self.spec.selectable.contains(&colour(v)),
                };
                (eligible && i != at).then_some(i)
            }));
            pool.sort_by_key(|&i| (power == TILE_POWERUP_DESTRUCT && run.board[i] == TILE_BLOCKER, run.order[i]));
        }
        for &draw in run.random_queue.iter().take(self.powers[&power] - 1) {
            if power == TILE_POWERUP_DYNAMITE {
                for p in self.neighbours(*picks.last().unwrap()) {
                    let v = colour(run.board[p]);
                    if (self.spec.selectable.contains(&v)
                        || matches!(v, TILE_WILDCARD | TILE_BLOCKER))
                        && !picks.contains(&p)
                        && !ring.contains(&p)
                    {
                        ring.push(p);
                    }
                }
                if pool.is_empty() {
                    std::mem::swap(&mut pool, &mut ring);
                }
            }
            if pool.is_empty() {
                break;
            }
            picks.push(pool.remove(draw as usize % pool.len()));
        }
        format!("OnActionMsg\t{power}\t{}", self.positions(picks))
    }

    pub(super) fn action(&self, run: &Type8Run, target: Option<i32>, chasing_score: bool) -> String {
        let w = self.spec.width;
        for (p, v) in run.board.iter().enumerate() {
            if self.spec.collectable.contains(v)
                && self
                    .spec
                    .shape
                    .get(p + w)
                    .is_none_or(|s| matches!(s, 0 | 4))
            {
                return format!("OnLevelEventMsg\t50\t{}\t{}", p % w, p / w);
            }
        }
        let desired = self
            .spec
            .outputs
            .iter()
            .find(|o| Some(o.definition_id) == target)
            .map(|o| o.value);
        // For a score record, leave supports under ore until the record is met.
        // Fallen tiles still resolve immediately, even on the last drop.
        let mut weights = vec![10; run.board.len()];
        for x in 0..w {
            let mut support = 0;
            for p in (x..run.board.len()).step_by(w) {
                if self.spec.collectable.contains(&run.board[p]) {
                    if !chasing_score {
                        support = 6;
                    } else if self.spec.goals.iter().any(|g| g.quota > 0 && g.value == run.board[p]) {
                        // The nearer the ore to the lip, the more it costs to
                        // dig below it. Gem drops never finish the board.
                        let depth = (p + w..run.board.len()).step_by(w)
                            .take_while(|&j| !matches!(self.spec.shape[j], 0 | 4)).count();
                        support = -120 / depth.max(1) as i32;
                    }
                }
                weights[p] += support;
            }
        }
        let mut best = (i32::MIN, Vec::new());
        let mut path = Vec::with_capacity(9);
        for &v in &self.spec.selectable {
            let need = self
                .spec
                .goals
                .iter()
                .zip(&run.collected)
                .any(|(g, &n)| g.value == v && n < g.quota);
            let weight = if Some(v) == desired {
                80
            } else if need {
                35
            } else {
                0
            };
            for start in 0..run.board.len() {
                self.extend((&run.board, &weights), v, start, &mut path, weight, &mut best);
            }
        }
        if best.0 < 0
            && let Some(i) = run
                .board
                .iter()
                .enumerate()
                .filter(|(_, v)| self.powers.contains_key(v))
                .max_by_key(|&(_, v)| match *v {
                    TILE_POWERUP_WILDTILE => 3,
                    TILE_POWERUP_SHUFFLE => 2,
                    _ => 1,
                })
                .map(|(i, _)| i)
        {
            return self.press(run, i);
        }
        assert!(!best.1.is_empty(), "no legal move: {:?}", run.board);
        format!("OnChainMsg\t{}", self.positions(best.1))
    }

    fn extend(
        &self,
        cells: (&[u16], &[i32]),
        v: u16,
        i: usize,
        path: &mut Vec<usize>,
        weight: i32,
        best: &mut (i32, Vec<usize>),
    ) {
        let tile = colour(cells.0[i]);
        if (tile != v && tile != TILE_WILDCARD) || path.contains(&i) {
            return;
        }
        path.push(i);
        let weight = weight + cells.1[i];
        if path.len() >= 3 && weight > best.0 {
            best.0 = weight;
            best.1.clone_from(path);
        }
        if path.len() < 9 {
            for p in self.neighbours(i) {
                self.extend(cells, v, p, path, weight, best);
            }
        }
        path.pop();
    }
}
