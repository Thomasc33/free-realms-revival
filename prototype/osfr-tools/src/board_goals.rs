//! The Goals panel of the two board games, checkers and chess: which of the offer's goals a turn
//! moved, and how the last ones stand when the game is over. The packets are the shared ones
//! (`minigame::goal_progress_packets` and its neighbours). These goals pay nothing.
use crate::minigame::{Goal, goal_done_packets, goal_failed_packets, goal_progress_packets};

/// The client's goals that count nothing before the game is over ("Defeat your opponent!").
const PRIMARY: u32 = 1;

/// What a turn moved: `before` and `now` say how often a goal's deed was done. A goal to avoid is
/// broken by its first count.
pub(crate) fn moved(goals: &[Goal], before: impl Fn(&Goal) -> u32, now: impl Fn(&Goal) -> u32) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for goal in goals.iter().filter(|goal| goal.category != PRIMARY) {
        let asked = goal.total.max(1);
        let (was, is) = (before(goal).min(asked), now(goal).min(asked));
        if is <= was {
            continue;
        }
        if goal.failure_condition {
            out.extend(goal_failed_packets(goal.id));
            continue;
        }
        if goal.total > 1 {
            out.extend(goal_progress_packets(goal.id, is));
        }
        if is == asked {
            out.extend(goal_done_packets(goal.id));
        }
    }
    out
}

/// What the end decides: the game itself, and after a win the goals to avoid that still stand.
pub(crate) fn ended(goals: &[Goal], won: bool, now: impl Fn(&Goal) -> u32) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for goal in goals {
        if goal.category == PRIMARY {
            out.extend(if won { goal_done_packets(goal.id) } else { goal_failed_packets(goal.id) });
        } else if goal.failure_condition && won && now(goal) == 0 {
            out.extend(goal_done_packets(goal.id));
        }
    }
    out
}
