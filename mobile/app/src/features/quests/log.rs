//! What the player has to do: the quest log, kept from the server's messages.
use super::opening::{self, Need, STAGES, Stage};
use freerealms_net::wire::quests::{Log, News, Pin, Quest};

/// (R) More quests than this are not kept: the server lets a player have far fewer at once.
const MOST: usize = 256;
/// Finished ones that are remembered.
const MOST_FINISHED: usize = 2048;

#[derive(Default)]
pub struct Book {
    /// The oldest first.
    pub quests: Vec<Quest>,
    /// Finished while this player was looking: id and name. The server only tells how many there were.
    pub finished: Vec<(i32, i32)>,
    tracked: Option<i32>,
    /// How many stages of the opening story are finished. `None` before the server said it.
    stages: Option<i32>,
    pub pin: Option<Pin>,
}

/// What to show first, and what it wants.
pub enum Now<'a> {
    Quest(&'a Quest),
    /// The story goes on when the player talks to its next guide.
    Next(&'static Stage),
}

impl Book {
    /// The log on arrival. It knows the opening story; the other quests come one by one, only once.
    pub fn arrive(&mut self, log: Log) {
        self.quests.retain(|quest| opening::stage_of(quest.id).is_none());
        self.quests.retain(|quest| log.quests.iter().all(|one| one.id != quest.id));
        let others = std::mem::replace(&mut self.quests, log.quests);
        self.quests.extend(others);
        self.stages = Some(log.finished);
        self.tracked = self.tracked.or(log.tracked);
    }

    pub fn hear(&mut self, news: &News) {
        let goal = |book: &mut Self, quest: i32, goal: i32, change: &dyn Fn(i32) -> i32| {
            let quest = book.quests.iter_mut().find(|one| one.id == quest);
            if let Some(goal) = quest.and_then(|quest| quest.goals.iter_mut().find(|one| one.id == goal)) {
                goal.count = change(goal.required);
            }
        };
        match news {
            News::Added { quest, track, .. } => {
                self.quests.retain(|one| one.id != quest.id);
                if self.quests.len() < MOST {
                    self.quests.push(quest.clone());
                }
                if *track {
                    self.tracked = Some(quest.id);
                }
            }
            News::Counted { quest, goal: at, count } => goal(self, *quest, *at, &|_| *count),
            News::GoalDone { quest, goal: at } => goal(self, *quest, *at, &|required| required.max(1)),
            News::Finished(id) => {
                let name = self.get(*id).map_or(0, |quest| quest.name);
                self.remove(*id);
                if self.finished.len() < MOST_FINISHED && !self.finished.iter().any(|(one, _)| one == id) {
                    self.finished.push((*id, name));
                }
                if let Some(at) = STAGES.iter().position(|stage| stage.quest == *id) {
                    self.stages = Some(at as i32 + 1);
                }
            }
            News::Dropped(id) => self.remove(*id),
            News::Offered(_) | News::Ended(_) => {}
        }
    }

    fn remove(&mut self, id: i32) {
        self.quests.retain(|quest| quest.id != id);
        self.tracked.take_if(|tracked| *tracked == id);
        self.pin.take_if(|pin| pin.quest == id);
    }

    pub fn get(&self, id: i32) -> Option<&Quest> {
        self.quests.iter().find(|quest| quest.id == id)
    }

    /// The names of what is finished, the newest first. Of quests outside the story that were finished
    /// on an earlier day the server tells nothing.
    pub fn finished_names(&self) -> impl Iterator<Item = i32> {
        let story = usize::try_from(self.stages.unwrap_or(0)).unwrap_or(0).min(STAGES.len());
        let others = self.finished.iter().rev().filter(|(id, _)| opening::stage_of(*id).is_none());
        others.map(|(_, name)| *name).chain(STAGES[..story].iter().rev().map(|stage| stage.name))
    }

    pub fn track(&mut self, id: i32) {
        self.tracked = Some(id);
    }

    /// The tracked quest; without one the story, and then the newest.
    pub fn now(&self) -> Option<Now<'_>> {
        let tracked = self.tracked.and_then(|id| self.get(id));
        let story = || self.quests.iter().find(|quest| opening::stage_of(quest.id).is_some());
        (tracked.or_else(story).map(Now::Quest))
            .or_else(|| self.next_stage().map(Now::Next))
            .or_else(|| self.quests.last().map(Now::Quest))
    }

    /// The stage of the story to begin, when none is going on.
    pub fn next_stage(&self) -> Option<&'static Stage> {
        let next = opening::next(self.stages?)?;
        self.get(next.quest).is_none().then_some(next)
    }
}

impl Now<'_> {
    /// What the opening story wants now. The server tells it for other quests, with a pin.
    pub fn need(&self) -> Option<Need> {
        match self {
            Self::Quest(quest) => opening::stage_of(quest.id).map(|stage| stage.need(quest)),
            Self::Next(stage) => Some(Need::At(stage.from)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freerealms_net::wire::quests::Goal;

    fn quest(id: i32, goals: &[i32]) -> Quest {
        let goals = goals.iter().map(|id| Goal { id: *id, required: 1, ..Goal::default() });
        Quest { id, name: id + 1, about: 0, goals: goals.collect() }
    }

    fn need(book: &Book) -> Option<Need> {
        book.now().and_then(|now| now.need())
    }

    #[test]
    fn the_story_leads_from_guide_to_guide() {
        let mut book = Book::default();
        assert!(book.now().is_none());
        book.arrive(Log::default());
        assert_eq!(need(&book), Some(Need::At(1)));
        let (id, goals) = (910001, [91000101, 91000102]);
        book.hear(&News::Added { quest: quest(id, &goals), again: false, track: true });
        assert_eq!(need(&book), Some(Need::Work(43)));
        book.hear(&News::GoalDone { quest: id, goal: goals[0] });
        assert_eq!(need(&book), Some(Need::At(2)));
        book.hear(&News::Counted { quest: id, goal: goals[1], count: 1 });
        assert_eq!(need(&book), Some(Need::At(1)), "back to who gave it");
        book.hear(&News::Finished(id));
        assert!(book.quests.is_empty() && book.finished == [(id, id + 1)]);
        assert!(matches!(book.now(), Some(Now::Next(stage)) if stage.quest == 910002));
        // Another place: the log comes again without the other quests, which stay.
        book.hear(&News::Added { quest: quest(7, &[1]), again: false, track: false });
        book.arrive(Log { quests: vec![quest(910002, &[91000201])], finished: 1, tracked: Some(910002) });
        assert_eq!(book.quests.iter().map(|quest| quest.id).collect::<Vec<_>>(), [910002, 7]);
        book.track(7);
        assert!(matches!(book.now(), Some(Now::Quest(quest)) if quest.id == 7));
        book.hear(&News::Dropped(7));
        assert!(matches!(book.now(), Some(Now::Quest(quest)) if quest.id == 910002));
        // What names nothing known changes nothing.
        book.hear(&News::Counted { quest: 1, goal: 2, count: 3 });
        book.hear(&News::GoalDone { quest: 910002, goal: 3 });
        assert_eq!(need(&book), Some(Need::At(1)));
    }
}
