//! The opening story, which begins with every new character. The server tells what is accepted and
//! counted, but not where things are nor who has the next step, so this says it: the stages, guides
//! and places of the server's `data/release/opening.json` (a test compares them).
use freerealms_net::wire::quests::{Goal, Quest};
use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Go to somebody or something of [`PEOPLE`], counted from 1.
    At(usize),
    /// Change to this job.
    Work(i32),
    /// Wear this item.
    Wear(i32),
}
use Need::{At, Wear, Work};

pub struct Stage {
    pub quest: i32,
    /// Text id of the title.
    pub name: i32,
    pub from: usize,
    pub to: usize,
    /// By goal id.
    needs: &'static [(i32, Need)],
}

const fn stage(quest: i32, name: i32, from: usize, to: usize, needs: &'static [(i32, Need)]) -> Stage {
    Stage { quest, name, from, to, needs }
}

/// In the order in which they are played.
#[rustfmt::skip]
pub const STAGES: [Stage; 17] = [
    stage(910001, 4419559, 1, 1, &[(91000101, Work(43)), (91000102, At(2))]),
    stage(910002, 4419563, 1, 3, &[(91000201, At(1)), (91000202, At(3))]),
    stage(910003, 4420042, 3, 3, &[(91000301, At(8)), (91000302, At(9)), (91000303, At(10)), (91000304, At(11))]),
    stage(910004, 4420050, 4, 4, &[(91000401, At(4)), (91000402, Work(45)), (91000403, Wear(13597)), (91000404, At(12)), (91000405, At(13)), (91000406, At(14))]),
    stage(910005, 4420058, 5, 5, &[(91000501, At(5)), (91000502, Work(14)), (91000503, At(15)), (91000504, At(16))]),
    stage(910006, 4420066, 5, 5, &[(91000601, Work(16)), (91000602, At(17))]),
    stage(910007, 4420074, 5, 5, &[(91000701, Work(43)), (91000702, Wear(30280)), (91000703, At(18))]),
    stage(910008, 4420082, 3, 3, &[(91000801, At(3)), (91000802, At(19))]),
    stage(910009, 4420090, 3, 6, &[(91000901, At(6))]),
    stage(910010, 4420098, 6, 6, &[(91001001, At(21)), (91001002, At(22)), (91001003, At(23))]),
    stage(910011, 4420106, 6, 6, &[(91001101, At(28))]),
    stage(910012, 4420114, 6, 7, &[(91001201, At(7)), (91001202, At(7))]),
    stage(910013, 5100479, 4, 4, &[(91001301, Work(45)), (91001302, At(12)), (91001303, At(13)), (91001304, At(14))]),
    stage(910014, 5100483, 5, 5, &[(91001401, Work(14)), (91001402, At(15))]),
    stage(910015, 5100487, 5, 5, &[(91001501, Work(14)), (91001502, At(16)), (91001503, Work(16)), (91001504, At(17))]),
    stage(910016, 5100581, 7, 27, &[(91001601, At(24)), (91001602, At(25)), (91001603, At(26)), (91001604, At(27))]),
    stage(910017, 5100609, 27, 27, &[(91001701, Work(1)), (91001702, Work(11)), (91001703, Work(35)), (91001704, Work(45)), (91001705, Wear(14794))]),
];

#[rustfmt::skip]
const PEOPLE: [(&str, [f32; 3]); 28] = [
    ("Darkthorne", [-1897.0, -39.7, 412.6]),
    ("Hero's Journal", [-1901.0, -39.7, 418.0]),
    ("Pappy Farnum", [-2184.5, -31.5, 328.1]),
    ("Mae Farnum", [-2112.8, -56.5, 208.5]),
    ("Cleetus Farnum", [-2078.4, -55.6, 200.8]),
    ("Bartle", [-1860.2, -51.3, 341.1]),
    ("Queen Valerian", [-1054.1, 4.6, 305.7]),
    ("Water Well", [-2113.0, -56.5, 222.0]),
    ("Fire", [-2123.0, -56.5, 215.0]),
    ("Fire", [-2133.0, -56.5, 226.0]),
    ("Fire", [-2124.0, -55.6, 237.0]),
    ("Collect Bundles of Rainleaf and Gummy Fruit", [-2122.5, -56.2, 206.9]),
    ("Collect Bundles of Rainleaf and Gummy Fruit", [-2116.3, -56.7, 199.3]),
    ("Cooking Table", [-2109.2, -56.6, 210.3]),
    ("Copper Ore", [-2072.0, -55.6, 207.0]),
    ("Smelt 5 Copper Bars", [-2076.0, -55.6, 190.0]),
    ("Anvil", [-2088.0, -54.8, 200.0]),
    ("Hooligan Wolf", [-2101.0, -46.0, 456.8]),
    ("Gloam Creature", [-2173.0, -31.5, 348.0]),
    ("Mac", [-1828.0, -51.3, 365.0]),
    ("Gloam Artifact", [-1858.0, -51.2, 355.0]),
    ("Gloam Artifact", [-1844.0, -54.5, 343.0]),
    ("Gloam Artifact", [-1838.0, -46.9, 370.0]),
    ("Ellandra Shieldbreaker", [-1179.1, 5.2, 226.8]),
    ("Maximus Axegrinder", [-1179.6, 5.6, 363.1]),
    ("Scotty Trackrunner", [-1080.5, 5.3, 415.0]),
    ("Captain Sunspark", [-1164.3, 5.6, 227.7]),
    // Mac is fought behind this door and nowhere else (`replaces_stage` in the server's `entrances.json`).
    ("Cobblestone Showdown", [-1872.0, -25.6, 656.0]),
];

/// The job and the slot (`EquipmentSlotDefinitions.txt`) in which an item of a [`Need::Wear`] is worn.
pub fn worn(item: i32) -> Option<(i32, i32)> {
    match item {
        13597 => Some((45, 3)),
        14794 => Some((45, 1)),
        30280 => Some((43, 7)),
        _ => None,
    }
}

/// What somebody becomes who works in a job of the story, by its profile id.
pub fn job(id: i32) -> &'static str {
    match id {
        1 => "an Adventurer",
        11 => "a Medic",
        14 => "a Miner",
        16 => "a Blacksmith",
        35 => "an Archer",
        43 => "a Brawler",
        45 => "a Chef",
        _ => "somebody else",
    }
}

/// Name and place of somebody of the story.
pub fn person(at: usize) -> Option<(&'static str, Vec3)> {
    PEOPLE.get(at.checked_sub(1)?).map(|(name, place)| (*name, Vec3::from(*place)))
}

pub fn stage_of(quest: i32) -> Option<&'static Stage> {
    STAGES.iter().find(|stage| stage.quest == quest)
}

/// The stage that begins when so many are finished.
pub fn next(finished: i32) -> Option<&'static Stage> {
    STAGES.get(usize::try_from(finished).ok()?)
}

impl Stage {
    /// What to do now: the first goal that is not done, or who has the reward.
    pub fn need(&self, quest: &Quest) -> Need {
        let goal = quest.goals.iter().find(|goal| !goal.done());
        goal.and_then(|goal| self.need_of(goal)).unwrap_or(At(self.to))
    }

    fn need_of(&self, goal: &Goal) -> Option<Need> {
        self.needs.iter().find(|(id, _)| *id == goal.id).map(|(_, need)| *need)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freerealms_net::wire::server::opening::{OpeningEngine, OpeningTrigger};
    use std::path::Path;

    #[test]
    fn the_story_is_the_servers() {
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototype/osfr-tools/data/release");
        let story = OpeningEngine::load(&content, None).unwrap();
        let first = story.actors().iter().map(|actor| actor.guid).min().unwrap();
        let index = |guid: u64| (guid - first) as usize + 1;
        assert_eq!((story.stages().len(), story.actors().len()), (STAGES.len(), PEOPLE.len() - 1));
        let doors = std::fs::read_to_string(content.join("../content/entrances.json")).unwrap();
        let door: Vec<_> = doors.lines().filter(|line| line.contains("\"replaces_stage\"")).collect();
        assert!(matches!(door[..], [one] if one.contains("\"at\": [-1872, -25.6, 656]") && one.contains("910011")));
        for actor in story.actors() {
            let (name, place) = person(index(actor.guid)).unwrap();
            assert!(actor.name == name && place.distance(actor.position.into()) < 0.2, "{name}");
        }
        for (stage, ours) in story.stages().iter().zip(&STAGES) {
            let (from, to) = (index(stage.giver_guid), index(stage.turnin_guid));
            assert_eq!((stage.id as i32, stage.title_id as i32, from, to), (ours.quest, ours.name, ours.from, ours.to));
            assert_eq!(stage.objectives.len(), ours.needs.len());
            for (goal, (id, need)) in stage.objectives.iter().zip(ours.needs) {
                assert_eq!(goal.id as i32, *id);
                let expected = match goal.trigger {
                    OpeningTrigger::Talk { actor_guid } | OpeningTrigger::Interact { actor_guid } => At(index(actor_guid)),
                    OpeningTrigger::ClassSelected { profile_id } => Work(profile_id),
                    OpeningTrigger::CosmeticEquipped { definition_id } => Wear(definition_id),
                    _ => continue,
                };
                assert_eq!(expected, *need, "{id}");
            }
        }
    }
}
