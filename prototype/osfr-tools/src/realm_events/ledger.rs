//! What must survive a restart, in one file beside the account store: the weekly goals, the task
//! boards, the slots that ended, and every reward still owed.
//!
//! Pay is written down here together with the reason for it (the slot is closed, the task is
//! done, the helper is paid) before anything reaches a gift box. After a crash the owed rows are
//! delivered again, but not one that already waits in the box under the same key. A reward
//! cannot have been claimed in between: owed rows are settled before anyone can log in.
use super::run::{Finished, Person};
use super::*;
use crate::gifts::{self, Parcel, Via};
use std::path::PathBuf;

const VERSION: u32 = 1;
/// Counts reach the disk this often; pay is written at once.
const SAVE_MS: u64 = 10_000;
/// A full Claim window is tried again this often.
const RETRY_MS: u64 = 60_000;
/// One event pays an account once in this time, from start to start as its bell counts.
const PAY_MINUTES: u64 = 60;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Book {
    schema_version: u32,
    /// Rotation key to the last slot whose event ended.
    slots: BTreeMap<String, u64>,
    realm: Count,
    clubs: BTreeMap<u64, Count>,
    boards: BTreeMap<u64, Board>,
    owed: Vec<Owed>,
    /// Event key to who was paid for it and the minute that run began.
    paid: BTreeMap<String, BTreeMap<u64, u64>>,
    /// Account to the items of `Content::once` it was given.
    had: BTreeMap<u64, BTreeSet<i32>>,
}

/// One weekly goal's count.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Count {
    goal: String,
    week: i64,
    /// Account to what it brought; never shown to others.
    helpers: BTreeMap<u64, u32>,
    reached: bool,
    paid: BTreeSet<u64>,
}

/// One account's tasks.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct Board {
    day: i64,
    week: i64,
    /// Task key to its count.
    counts: BTreeMap<String, u32>,
    done: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Owed {
    key: String,
    account: u64,
    reward: Reward,
    note: String,
}

#[derive(Debug)]
pub struct Ledger {
    path: PathBuf,
    store: PathBuf,
    book: Book,
    dirty: bool,
    save_at: u64,
    settle_at: u64,
}

/// Monday starts a week (day 0, 1970-01-01, was a Thursday).
fn week(day: i64) -> i64 {
    (day + 3).div_euclid(7)
}

fn weekly(goals: &[Goal], week: i64) -> Option<&Goal> {
    goals.get(week.rem_euclid(goals.len().max(1) as i64) as usize)
}

fn counted(counts: &[Counts], done: &Done) -> u32 {
    counts.iter().map(|count| count.of(done)).max().unwrap_or(0)
}

/// Take out of each new reward what its account was given before and cannot have twice.
fn give_once(had: &mut BTreeMap<u64, BTreeSet<i32>>, once: &BTreeSet<i32>, fresh: &mut [Owed]) {
    for owed in fresh {
        owed.reward.items.retain(|(id, _)| !once.contains(id) || had.entry(owed.account).or_default().insert(*id));
    }
}

impl Count {
    fn sum(&self) -> u32 {
        self.helpers.values().fold(0, |sum, n| sum.saturating_add(*n))
    }

    /// Start `goal` for `week`, unless it is the one being counted.
    fn turn(&mut self, goal: &Goal, week: i64) {
        if self.goal != goal.key || self.week != week {
            *self = Self { goal: goal.key.clone(), week, ..Self::default() };
        }
    }

    fn line(&self, goal: &Goal) -> String {
        let target = goal.target_for(self.helpers.len());
        let done = if self.reached { target } else { self.sum().min(target) };
        let text = fill(&goal.text, &[("target", &target)]);
        let state = if self.reached { "done, thank you all!".into() } else { format!("{done} of {target}") };
        format!("{text}: {state}")
    }

    /// Count `amount` from `account`. True when the goal was reached by it.
    fn add(&mut self, goal: &Goal, account: u64, amount: u32) -> bool {
        let own = self.helpers.entry(account).or_default();
        *own = own.saturating_add(amount);
        let reached = !self.reached && self.sum() >= goal.target_for(self.helpers.len());
        self.reached |= reached;
        reached
    }

    /// Everyone who helped and was not paid yet, once the goal is reached.
    fn pay(&mut self, goal: &Goal, id: &str, owed: &mut Vec<Owed>) {
        if !self.reached {
            return;
        }
        for account in self.helpers.keys().filter(|account| self.paid.insert(**account)) {
            owed.push(Owed {
                key: format!("{id}/{}/{}", goal.key, self.week),
                account: *account,
                reward: goal.reward.clone(),
                note: "Thank you for helping!".into(),
            });
        }
    }
}

impl Ledger {
    /// Beside `store`, the account store. A damaged file is set aside, never overwritten.
    pub fn load(store: &Path) -> io::Result<Self> {
        let path = store.with_file_name("realm-events.json");
        let book = match std::fs::read(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Book::default(),
            Err(error) => return Err(error),
            Ok(bytes) => match serde_json::from_slice::<Book>(&bytes) {
                Ok(book) if book.schema_version == VERSION => book,
                _ => {
                    // The name that every damaged save gets: savesync leaves those out of its copies.
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                    std::fs::rename(&path, path.with_extension(format!("json.corrupt-{}", now.as_secs())))?;
                    Book::default()
                }
            },
        };
        Ok(Self { path, store: store.to_owned(), book, dirty: false, save_at: 0, settle_at: 0 })
    }

    pub fn slots(&self) -> &BTreeMap<String, u64> {
        &self.book.slots
    }

    /// Count one deed for its player's board, club and realm. Answers the lines to say, each with
    /// the account it is for, `None` for everybody.
    pub fn count(&mut self, content: &Content, person: &Person, done: &Done, day: i64) -> Vec<(Option<u64>, String)> {
        let (week, account) = (week(day), person.account);
        let mut lines = Vec::new();
        let Book { realm, clubs, boards, owed, had, .. } = &mut self.book;
        let before = owed.len();
        let board = boards.entry(account).or_default();
        if (board.day, board.week) != (day, week) {
            let same_week = board.week == week;
            // A new day drops the daily rows, a new week all of them; a missed one costs nothing.
            let keep = |key: &str| same_week && content.weekly.of(week).any(|task| task.key == key);
            board.counts.retain(|key, _| keep(key));
            board.done.retain(|key| keep(key));
            (board.day, board.week) = (day, week);
        }
        for (task, daily) in tasks(content, day) {
            let amount = counted(&task.counts, done);
            if amount == 0 || board.done.contains(&task.key) {
                continue;
            }
            let count = board.counts.entry(task.key.clone()).or_default();
            *count = count.saturating_add(amount).min(task.target);
            self.dirty = true;
            let text = fill(&task.text, &[("target", &task.target)]);
            if *count < task.target {
                lines.push((Some(account), format!("{text}: {count} of {}", task.target)));
                continue;
            }
            board.done.insert(task.key.clone());
            let number = if daily { day } else { week };
            owed.push(Owed {
                key: format!("task/{}/{number}", task.key),
                account,
                reward: task.reward.clone(),
                note: text.clone(),
            });
            lines.push((Some(account), format!("{text}: done!")));
        }
        if let Some(goal) = weekly(&content.realm_goals, week) {
            realm.turn(goal, week);
            let amount = counted(&goal.counts, done);
            if amount > 0 {
                self.dirty = true;
                let tenth = |count: &Count| count.sum() * 10 / goal.target_for(count.helpers.len()).max(1);
                let old = tenth(realm);
                if realm.add(goal, account, amount) {
                    lines.push((None, format!("Together we did it! {}", realm.line(goal))));
                } else if !realm.reached && tenth(realm) > old {
                    lines.push((None, realm.line(goal)));
                }
                realm.pay(goal, "goal", owed);
            }
        }
        if person.club != 0 && let Some(goal) = weekly(&content.club_goals, week) {
            let amount = counted(&goal.counts, done);
            if amount > 0 {
                self.dirty = true;
                let club = clubs.entry(person.club).or_default();
                club.turn(goal, week);
                if club.add(goal, account, amount) {
                    lines.push((None, format!("A club did it! {}", club.line(goal))));
                }
                club.pay(goal, &format!("club/{}", person.club), owed);
            }
        }
        if owed.len() > before {
            give_once(had, &content.once, &mut owed[before..]);
            self.settle_at = 0;
        }
        lines
    }

    /// An event ended: its slot is closed and every helper is owed the same, however it was
    /// started, but an account only once for the runs that began within `PAY_MINUTES`. Answers
    /// the lines for those who had theirs.
    pub fn finish(&mut self, content: &Content, finished: &Finished) -> Vec<(u64, String)> {
        let mut lines = Vec::new();
        let Some(event) = content.event(&finished.event) else {
            return lines;
        };
        if let Some((rotation, slot)) = &finished.slot {
            self.book.slots.insert(rotation.clone(), *slot);
            self.dirty = true;
        }
        let reward = if finished.won { Some(&event.reward) } else { event.try_reward.as_ref() };
        let Some(reward) = reward else { return lines };
        let before = self.book.owed.len();
        let paid = self.book.paid.entry(event.key.clone()).or_default();
        // Either way round, so that a clock set back shuts nobody out for long.
        paid.retain(|_, began| finished.began.abs_diff(*began) < PAY_MINUTES);
        for account in finished.helpers.keys() {
            if paid.contains_key(account) {
                let title = &event.title;
                lines.push((*account, format!("{title}: you had your reward for this hour already. Thank you all the same!")));
                continue;
            }
            paid.insert(*account, finished.began);
            self.book.owed.push(Owed {
                key: format!("event/{}", finished.id),
                account: *account,
                reward: reward.clone(),
                note: event.title.clone(),
            });
            self.dirty = true;
        }
        give_once(&mut self.book.had, &content.once, &mut self.book.owed[before..]);
        self.settle_at = 0;
        lines
    }

    /// Save what changed and deliver what is owed. Nothing is delivered unless it is on disk.
    pub fn settle(&mut self, now_ms: u64) -> io::Result<()> {
        let due = !self.book.owed.is_empty() && now_ms >= self.settle_at;
        if self.dirty && (due || now_ms >= self.save_at) {
            self.save(now_ms)?;
        }
        if !due {
            return Ok(());
        }
        self.settle_at = now_ms + RETRY_MS;
        let before = self.book.owed.len();
        let store = self.store.clone();
        self.book.owed.retain(|owed| match deliver(&store, owed) {
            Ok(()) => false,
            Err(error) => {
                println!("{}", serde_json::json!({"event": "realm_reward_waits",
                    "account": owed.account, "key": owed.key, "reason": error.to_string()}));
                true
            }
        });
        if self.book.owed.len() < before {
            // Until this is on disk the old file still owes it, so a failed save is tried again.
            self.dirty = true;
            self.save(now_ms)?;
        }
        Ok(())
    }

    fn save(&mut self, now_ms: u64) -> io::Result<()> {
        self.save_at = now_ms + SAVE_MS;
        self.book.schema_version = VERSION;
        let text = serde_json::to_string(&self.book).map_err(io::Error::other)?;
        crate::character_store::replace_bytes(&self.path, text.as_bytes())?;
        self.dirty = false;
        Ok(())
    }

    /// What a player reads on a board: their tasks, the club's goal, the realm's.
    pub fn read(&self, content: &Content, person: &Person, day: i64) -> Vec<String> {
        let week = week(day);
        let mut lines = Vec::new();
        let board = self.book.boards.get(&person.account);
        for (task, daily) in tasks(content, day) {
            // An old board's counts are of another day.
            let now = board.filter(|b| b.week == week && (!daily || b.day == day));
            let text = fill(&task.text, &[("target", &task.target)]);
            let count = now.and_then(|b| b.counts.get(&task.key)).copied().unwrap_or(0);
            let state = match now.is_some_and(|b| b.done.contains(&task.key)) {
                true => "done!".into(),
                false => format!("{count} of {}", task.target),
            };
            lines.push(format!("{}: {text}: {state}", if daily { "Today" } else { "This week" }));
        }
        lines.extend(self.club_line(content, person, day));
        if let Some(goal) = weekly(&content.realm_goals, week) {
            let mut count = self.book.realm.clone();
            count.turn(goal, week);
            lines.push(format!("Everyone together: {}", count.line(goal)));
        }
        lines
    }

    pub fn club_line(&self, content: &Content, person: &Person, day: i64) -> Option<String> {
        let goal = weekly(&content.club_goals, week(day)).filter(|_| person.club != 0)?;
        let mut count = self.book.clubs.get(&person.club).cloned().unwrap_or_default();
        count.turn(goal, week(day));
        Some(format!("Your club: {}", count.line(goal)))
    }
}

/// Today's tasks, then this week's; `true` marks a daily one.
fn tasks(content: &Content, day: i64) -> impl Iterator<Item = (&Task, bool)> {
    let daily = content.daily.of(day).map(|task| (task, true));
    daily.chain(content.weekly.of(week(day)).map(|task| (task, false)))
}

fn deliver(store: &Path, owed: &Owed) -> Result<(), gifts::GiftError> {
    let waits = gifts::load(&gifts::box_path(store, owed.account))?;
    if waits.pending.iter().any(|gift| gift.key.as_deref() == Some(owed.key.as_str())) {
        return Ok(());
    }
    let parcel = Parcel {
        key: Some(owed.key.clone()),
        name: owed.reward.name.clone(),
        items: owed.reward.items.clone(),
        coins: owed.reward.coins,
        from: "Free Realms".into(),
        note: owed.note.clone(),
        via: Via::Staff,
        character: None,
    };
    gifts::deliver(store, owed.account, parcel).map(|_| ())
}
