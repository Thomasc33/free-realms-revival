//! Talking to an NPC: the menu a click opens (26/9), the dialogue that follows (26/3), a quest offer
//! (49/1), and the answers.
use super::{Op, Reader, Writer};
use osfr_tools::npc_interaction::{NpcInteractRequest, decode_dialogue_26_3, decode_quest_offer_49_1};

pub use osfr_tools::npc_interaction::{
    GOODBYE_CHOICE_RESPONSE as GOODBYE_CHOICE, QUEST_CHOICE_RESPONSE as QUEST_CHOICE,
};

pub const MENU: Op = Op::Kind(26, 9);
pub const DIALOGUE: Op = Op::Kind(26, 3);
/// The server ends a dialogue.
pub const CLOSE: Op = Op::Kind(26, 4);
pub const QUEST_OFFER: Op = Op::Kind(49, 1);

/// The most rows the server puts in a menu.
const MAX_CHOICES: u32 = 128;

/// The numbers named `text`, `name` and so on are ids for [`crate::text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What to answer with.
    pub id: i32,
    /// In a menu its picture, an image set that tells what kind of row it is; else 0.
    pub icon: i32,
    pub text: i32,
}

/// What can be done with a clicked actor. Pick one with [`select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub guid: u64,
    pub choices: Vec<Choice>,
}

/// An NPC speaks and waits for an [`answer`]. `GOODBYE_CHOICE` among the ids ends the talk;
/// `QUEST_CHOICE` leads to a [`QuestOffer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialogue {
    pub text: i32,
    pub choices: Vec<Choice>,
}

/// A quest is offered and stays open until [`answer_quest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuestOffer {
    pub quest: u32,
    pub name: i32,
    pub intro: i32,
    pub description: i32,
}

pub fn menu(message: &[u8]) -> Option<Menu> {
    if !MENU.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let guid = r.u64()?;
    r.skip(1)?;
    let count = r.u32().filter(|count| *count <= MAX_CHOICES)?;
    let choices = (0..count).map(|_| {
        let (id, icon, text) = (r.i32()?, r.i32()?, r.i32()?);
        r.skip(16)?;
        Some(Choice { id, icon, text })
    });
    Some(Menu { guid, choices: choices.collect::<Option<_>>()? })
}

pub fn dialogue(message: &[u8]) -> Option<Dialogue> {
    if !DIALOGUE.matches(message) {
        return None;
    }
    let said = decode_dialogue_26_3(message).ok()?;
    let choice = |row: &[u32; 5]| Choice { id: row[0] as i32, icon: 0, text: row[2] as i32 };
    Some(Dialogue { text: said.initial_dwords[0] as i32, choices: said.choices.iter().map(choice).collect() })
}

pub fn quest_offer(message: &[u8]) -> Option<QuestOffer> {
    if !QUEST_OFFER.matches(message) {
        return None;
    }
    let offer = decode_quest_offer_49_1(message).ok()?;
    Some(QuestOffer {
        quest: offer.quest_id,
        name: offer.name_string_id as i32,
        intro: offer.intro_text_string_id as i32,
        description: offer.description_string_id as i32,
    })
}

/// Click on an actor. What follows is mostly a [`Menu`] or a [`Dialogue`].
pub fn interact(guid: u64) -> Vec<u8> {
    NpcInteractRequest { target: guid, trailing_flag: false }.encode()
}

/// Pick a row of a [`Menu`].
pub fn select(guid: u64, choice: i32) -> Vec<u8> {
    Writer::new(26, 10).u64(guid).i32(choice).done()
}

/// Answer a [`Dialogue`].
pub fn answer(choice: i32) -> Vec<u8> {
    Writer::new(26, 6).i32(choice).done()
}

pub fn answer_quest(quest: u32, yes: bool) -> Vec<u8> {
    Writer::new(49, 2).u16(0).u32(quest).u8(yes.into()).done()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the server's own writers where it has public ones; the menu as `interaction_list_packet`.
    #[test]
    fn a_talk_is_read_whole_or_not_at_all() {
        use osfr_tools::npc_interaction::*;
        let words = |words: &[i32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        let rows = words(&[2, 4, 11, 3300, 0, 0, 0, 0, -5, 12, 30139, 0, 0, 0, 0]);
        let list = [&[26, 0, 9, 0], &9u64.to_le_bytes()[..], &[0], &rows].concat();
        let choices = |rows: [(i32, i32, i32); 2]| rows.map(|(id, icon, text)| Choice { id, icon, text }).to_vec();
        assert_eq!(menu(&list), Some(Menu { guid: 9, choices: choices([(4, 11, 3300), (-5, 12, 30139)]) }));
        let mut said = decode_dialogue_26_3(&[&[26, 0, 3, 0][..], &[0; 89]].concat()).unwrap();
        said.initial_dwords[0] = 24940;
        said.choices = vec![dialogue_choice_row(310, 77), dialogue_choice_row(GOODBYE_CHOICE_RESPONSE, 8075)];
        let said = encode_dialogue_26_3(&said).unwrap();
        assert_eq!(dialogue(&said), Some(Dialogue { text: 24940, choices: choices([(310, 0, 77), (300, 0, 8075)]) }));
        let mut offer = [&[49, 0, 1, 0, 0, 0], &words(&[501, 1, 2, 3, 4, 5])[..], &[0; 84]].concat();
        assert_eq!(quest_offer(&offer), Some(QuestOffer { quest: 501, name: 3, intro: 1, description: 4 }));
        for end in 0..list.len() {
            assert_eq!(menu(&list[..end]), None);
        }
        for end in 0..said.len() {
            assert_eq!(dialogue(&said[..end]), None);
        }
        for end in 0..offer.len() {
            assert_eq!(quest_offer(&offer[..end]), None);
        }
        // A count the message does not hold, and another kind of the quest family.
        for count in [3, 129, -1] {
            assert_eq!(menu(&[&list[..13], &words(&[count]), &list[17..]].concat()), None);
        }
        offer[2] = 3;
        assert_eq!(quest_offer(&offer), None);
        assert_eq!(answer_quest(5, true), [49, 0, 2, 0, 0, 0, 5, 0, 0, 0, 1]);
    }
}
