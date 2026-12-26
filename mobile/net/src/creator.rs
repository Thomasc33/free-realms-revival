//! What a new character may look like: the creator's own tables in the player's client
//! (`CharacterCreateCustomization*.txt`), without the rows that the server would refuse. Every row is
//! tried with the server's own rule, `Resources::resolve`.
use crate::{
    looks::{self, StartingLook},
    packets::{Actor, text},
};
use osfr_tools::{
    identity::{NativeCreation, Resources},
    startup_world::NpcAttachment,
};
use std::{collections::HashMap, path::Path};

/// Something about the look that is chosen by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Face,
    Skin,
    Hair,
    HairColor,
    Eyes,
    Beard,
    Wings,
    Paint,
    Clothes,
}

impl Part {
    /// In the order of the client's `CharacterCreateCategories.txt`, with the face paint before the clothes.
    const ALL: [(Self, &'static str); 9] = [
        (Self::Face, "FaceType"),
        (Self::Skin, "SkinTone"),
        (Self::Hair, "HairStyle"),
        (Self::HairColor, "HairColor"),
        (Self::Eyes, "EyeColor"),
        (Self::Beard, "FaceHair"),
        (Self::Wings, "WingsPixie"),
        (Self::Paint, "FacePaint"),
        (Self::Clothes, "Clothes"),
    ];

    /// The places in `NativeCreation::choices` that it fills. Clothes are feet, legs and chest, then
    /// the colour of each.
    fn places(self) -> &'static [usize] {
        match self {
            Self::Face => &[1],
            Self::Hair => &[2],
            Self::Beard | Self::Wings => &[3],
            Self::Paint => &[4],
            Self::Skin => &[5],
            Self::Clothes => &[7, 8, 9, 13, 14, 15],
            Self::Eyes => &[18],
            Self::HairColor => &[19],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    /// The row's `ICON_ID` and `ICON_TINT`. For the two colours the tint is the colour itself, an id
    /// of `Tints.xml`.
    pub icon: i32,
    pub tint: i32,
    /// One for each of `Part::places`.
    values: Vec<i32>,
}

/// One of the four bodies, with all that fits it. A part without choices is left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub look: StartingLook,
    /// What the original creator opens with.
    start: [i32; 21],
    pub parts: Vec<(Part, Vec<Choice>)>,
}

/// A character being made: which kind, and the chosen row of each of its parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub kind: usize,
    pub picks: Vec<usize>,
}

/// The parts that a name can be put together from.
#[derive(Clone, Debug, Default, PartialEq)]
struct Names {
    female: Vec<String>,
    male: Vec<String>,
    prefixes: Vec<String>,
    suffixes: Vec<String>,
}

pub struct Offer {
    pub kinds: Vec<Kind>,
    names: Names,
    resources: Resources,
}

/// In the order of the buttons.
const KINDS: [(StartingLook, &str, &str); 4] = [
    (StartingLook::HumanFemale, "Human", "Female"),
    (StartingLook::HumanMale, "Human", "Male"),
    (StartingLook::PixieFemale, "Pixie", "Female"),
    (StartingLook::PixieMale, "Pixie", "Male"),
];

impl Offer {
    /// `client` is the folder with the player's own `Resources`.
    pub fn load(client: &Path) -> Result<Self, String> {
        let folder = client.join("Resources");
        let resources = Resources::load(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        let tables = folder.join("CharacterCreate");
        let items = Items {
            mapping: looks::column(&tables.join("CharacterCreateItemMappings.txt"), 5)?,
            value: looks::column(&tables.join("ItemDefinitions.txt"), 25)?,
            tint: looks::column(&tables.join("ItemDefinitions.txt"), 19)?,
            sets: looks::table(&tables.join("CharacterCreateItemClothingSets.txt"))?,
        };
        let mut rows = Vec::new();
        for (part, name) in Part::ALL {
            rows.push((part, looks::table(&folder.join(format!("CharacterCreateCustomization{name}.txt")))?));
        }
        let mut kinds = Vec::new();
        for (look, race, gender) in KINDS {
            let start = looks::new_character(client, look, "Willow", "Fern")?.choices;
            let mut kind = Kind { look, start, parts: Vec::new() };
            for (part, rows) in &rows {
                let fits = |row: &&Vec<String>| row.get(4).is_some_and(|r| r == race) && row.get(5).is_some_and(|g| g == gender);
                let choices = rows.iter().filter(fits).filter_map(|row| items.choice(*part, row));
                let choices: Vec<_> = choices.filter(|choice| resources.resolve(kind.with(*part, choice)).is_ok()).collect();
                if !choices.is_empty() {
                    kind.parts.push((*part, choices));
                }
            }
            kinds.push(kind);
        }
        let names = Names::parse(&looks::read(&tables.join("CharacterCreateNames.txt"))?);
        Ok(Self { kinds, names, resources })
    }

    /// The kind as the original creator opens with it.
    pub fn start(&self, kind: usize) -> Draft {
        let Some(one) = self.kinds.get(kind) else { return Draft::default() };
        let known = |(part, choices): &(Part, Vec<Choice>)| {
            let same = |choice: &Choice| part.places().iter().zip(&choice.values).all(|(at, value)| one.start[*at] == *value);
            // Without the colours, which the starting set does not name.
            let worn = |choice: &Choice| part.places().iter().zip(&choice.values).take(3).all(|(at, value)| one.start[*at] == *value);
            choices.iter().position(same).or_else(|| choices.iter().position(worn)).unwrap_or(0)
        };
        Draft { kind, picks: one.parts.iter().map(known).collect() }
    }

    /// Another look for the same kind, from any numbers.
    pub fn shuffle(&self, draft: &mut Draft, mut random: impl FnMut() -> usize) {
        let Some(kind) = self.kinds.get(draft.kind) else { return };
        draft.picks = kind.parts.iter().map(|(_, choices)| random() % choices.len().max(1)).collect();
    }

    /// A first and a last name from the client's own lists.
    pub fn name(&self, kind: usize, mut random: impl FnMut() -> usize) -> (String, String) {
        let mut pick = |from: &[String]| from.get(random() % from.len().max(1)).cloned().unwrap_or_default();
        let female = self.kinds.get(kind).is_some_and(|kind| kind.look.female());
        let first = pick(if female { &self.names.female } else { &self.names.male });
        (first, pick(&self.names.prefixes) + &pick(&self.names.suffixes))
    }

    /// The request for the server.
    pub fn creation(&self, draft: &Draft, first: &str, last: &str) -> Option<NativeCreation> {
        let kind = self.kinds.get(draft.kind)?;
        let mut choices = kind.start;
        for ((part, all), pick) in kind.parts.iter().zip(&draft.picks) {
            part.put(all.get(*pick)?, &mut choices);
        }
        Some(looks::creation(choices, first, last))
    }

    /// How the server will show it.
    pub fn figure(&self, draft: &Draft) -> Option<Actor> {
        let made = self.resources.resolve(self.creation(draft, "Willow", "Fern")?).ok()?;
        Some(Actor {
            model: made.model,
            head: made.head,
            hair: made.hair,
            customization: made.model_customization,
            face_paint: made.face_paint,
            skin_tone: made.skin_tone,
            eye_color: made.eye_color,
            hair_color: made.hair_color,
            attachments: made
                .attachments
                .into_iter()
                .map(|worn| NpcAttachment {
                    model_name: worn.model_name,
                    texture_alias: worn.texture_alias,
                    tint_alias: worn.tint_alias,
                    tint_id: worn.tint_id,
                    composite_effect_id: worn.composite_effect_id,
                    slot: worn.slot,
                })
                .collect(),
            ..Actor::person()
        })
    }
}

impl Part {
    fn put(self, choice: &Choice, choices: &mut [i32; 21]) {
        for (at, value) in self.places().iter().zip(&choice.values) {
            choices[*at] = *value;
        }
    }
}

impl Kind {
    fn with(&self, part: Part, choice: &Choice) -> NativeCreation {
        let mut choices = self.start;
        part.put(choice, &mut choices);
        looks::creation(choices, "Willow", "Fern")
    }
}

/// From a row's `ITEM_ID` to what the server is sent, see `looks::new_character`.
struct Items {
    mapping: HashMap<i32, i32>,
    value: HashMap<i32, i32>,
    tint: HashMap<i32, i32>,
    sets: Vec<Vec<String>>,
}

impl Items {
    /// `#GUID^ICON_ID^ICON_TINT^ITEM_ID^RACE^GENDER^NAME^DESCRIPTION^`
    fn choice(&self, part: Part, row: &[String]) -> Option<Choice> {
        let number = |at: usize| row.get(at)?.trim().parse::<i32>().ok();
        let item = *self.mapping.get(&number(3)?)?;
        let values = if part == Part::Clothes {
            let set = self.sets.iter().find(|set| set.first().is_some_and(|id| id.parse() == Ok(item)))?;
            let worn: Vec<i32> = (4..7).map(|at| set.get(at)?.parse().ok()).collect::<Option<_>>()?;
            let tints = worn.iter().map(|id| self.tint.get(id).copied().unwrap_or(0).max(0));
            worn.iter().copied().chain(tints).collect()
        } else {
            vec![*self.value.get(&item)?]
        };
        // The table's own words are notes of the makers, with typing errors. Only for faces they are
        // better: there the text is one too ("Fairy Female Head China").
        let note = row.get(7).map(|note| note.trim_end_matches(" Face Type").to_owned());
        let name = number(6).and_then(text).filter(|_| part != Part::Face).or(note).unwrap_or_default();
        Some(Choice { name, icon: number(1)?, tint: number(2)?, values })
    }
}

impl Names {
    /// `#GLOSSARY_ID^NAME^PART_ID^`
    fn parse(table: &str) -> Self {
        let mut names = Self::default();
        for line in table.lines() {
            let mut cells = line.split('^');
            let (Some(id), Some(name)) = (cells.next(), cells.next()) else { continue };
            let to = match () {
                _ if id.starts_with("female.first.name.") => &mut names.female,
                _ if id.starts_with("male.first.name.") => &mut names.male,
                _ if id.starts_with("last.name.prefix.") => &mut names.prefixes,
                _ if id.starts_with("last.name.suffix.") => &mut names.suffixes,
                _ => continue,
            };
            to.push(name.trim().into());
        }
        names
    }
}

/// The server's answer about a name (`NameCheckStatus`, `CharacterCreateStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    Taken,
    Rude,
    FirstTooShort,
    LastTooShort,
    FirstTooLong,
    LastTooLong,
    /// Letters that may not be in a name.
    Letters,
    /// The account has no room for another character.
    Full,
    /// The server could not do it, or gave an answer that nobody knows.
    Trouble,
}

impl Verdict {
    /// The code of a check-name reply.
    pub(crate) fn of_name(code: i32) -> Self {
        match code {
            1 => Self::Good,
            2 => Self::Taken,
            3 => Self::Rude,
            4 | -1 => Self::Letters,
            7 => Self::FirstTooShort,
            8 => Self::LastTooShort,
            9 => Self::FirstTooLong,
            10 => Self::LastTooLong,
            _ => Self::Trouble,
        }
    }

    /// The code of a create reply.
    pub(crate) fn of_creation(code: u32) -> Self {
        match code {
            1 => Self::Good,
            4 | 5 => Self::Taken,
            6 => Self::Full,
            // Any name that may not be; `create` asks what is wrong with it.
            7 => Self::Rude,
            _ => Self::Trouble,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Good => "This name is free.",
            Self::Taken => "Somebody already has this name. Try another one.",
            Self::Rude => "This name is not allowed. Try another one.",
            Self::FirstTooShort => "The first name needs at least 2 letters.",
            Self::LastTooShort => "The last name needs at least 2 letters.",
            Self::FirstTooLong => "The first name is too long: 14 letters at most.",
            Self::LastTooLong => "The last name is too long: 16 letters at most.",
            Self::Letters => "Only letters, please. A space, - or ' may stand between two letters.",
            Self::Full => "There is no room for another character. Delete one first.",
            Self::Trouble => "The world could not make this character. Please try again.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_may_not_be_is_not_blamed_on_its_letters() {
        assert_eq!(Verdict::of_creation(7), Verdict::Rude);
    }

    #[test]
    fn names_come_from_their_own_lists() {
        let names = Names::parse(
            "#GLOSSARY_ID^NAME^PART_ID^\r\nfemale.first.name.1^Abby^1^\r\nmale.first.name.1^Bob^1^\r\n\
             last.name.prefix.1^Agate^2^\r\nlast.name.suffix.1^bee^2^\r\ncharacter.name.format^[x]^0^\r\nbroken\r\n",
        );
        assert_eq!((names.female, names.male), (vec!["Abby".to_owned()], vec!["Bob".to_owned()]));
        assert_eq!((names.prefixes, names.suffixes), (vec!["Agate".to_owned()], vec!["bee".to_owned()]));
    }

    /// With the player's own files: `FREEREALMS_GAME=<folder with client>`.
    #[test]
    fn everything_offered_is_accepted_by_the_server() {
        let Some(game) = std::env::var_os("FREEREALMS_GAME") else { return };
        let offer = Offer::load(&Path::new(&game).join("client")).unwrap();
        let count = |part: Part| offer.kinds.iter().map(|kind| kind.parts.iter().filter(|(p, _)| *p == part).map(|(_, c)| c.len()).sum()).collect::<Vec<usize>>();
        for (part, _) in Part::ALL {
            println!("{part:?}: {:?}", count(part));
        }
        assert_eq!(count(Part::Face), [3; 4]);
        assert_eq!(count(Part::Skin), [6; 4]);
        assert_eq!((count(Part::Beard)[1], count(Part::Wings)), (7, vec![0, 0, 6, 6]));
        let mut seed = 7usize;
        let mut random = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            seed >> 33
        };
        for kind in 0..offer.kinds.len() {
            let mut draft = offer.start(kind);
            for _ in 0..200 {
                assert!(offer.figure(&draft).is_some(), "{draft:?}");
                let (first, last) = offer.name(kind, &mut random);
                assert!((2..=14).contains(&first.len()) && (2..=16).contains(&last.len()), "{first} {last}");
                offer.shuffle(&mut draft, &mut random);
            }
        }
        assert_eq!(offer.figure(&Draft { kind: 9, picks: vec![] }), None);
    }
}
