//! Clothes of a pack with a model of their own, sent to a player whose client has not got the pack.
//! The 2014 client closes when a file of its own figure is missing ("first profile failed"), so such
//! a player gets the clothes of the game that the pack's `like` names. Only what is sent changes: the
//! item stays owned, worn and saved, and shows as it is once the launcher names the pack
//! (`mods::named`). Another player's clothes are the same trap: with one missing file the wearer is
//! gone from the screen, body and name. So they leave the wearer as they are, and `as_seen` puts the
//! stand-ins in for each viewer who has not got the pack.

use super::{Definition, Inventory, invalid, past_model_strings};
use crate::mods::{STAND_INS, StandIn, basics::{NEW_IDS, own_start}};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs, io,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

/// By item: the pack that has its model, and the item as the others are sent it.
pub(super) type StandIns = BTreeMap<i32, (String, Definition)>;

/// The last messages made for viewers without some packs: (those packs, the message as it is, the
/// message for them if it is another one). One change of clothes goes to everybody near, so it is made
/// once for all who lack the same packs. (R) More looks than `SEEN` going out by turns are made again
/// for each viewer. For a look without a piece of such a pack that is one search for each pack's start
/// of a name; with one it is a search for each of that pack's clothes, 6 ms for the 2000 that a world
/// can have.
pub(super) type Seen = Mutex<VecDeque<(Vec<String>, Vec<u8>, Option<Vec<u8>>)>>;
const SEEN: usize = 8;

fn text(text: &str) -> impl Iterator<Item = u8> + '_ {
    (text.len() as i32).to_le_bytes().into_iter().chain(text.bytes())
}

/// Put `to` wherever `bytes` has `from`; whether it had.
fn swap(bytes: &mut Vec<u8>, from: &[u8], to: &[u8]) -> bool {
    let (mut at, mut found) = (0, false);
    while let Some(next) = bytes[at..].windows(from.len()).position(|part| part == from) {
        let start = at + next;
        bytes.splice(start..start + from.len(), to.iter().copied());
        (at, found) = (start + to.len(), true);
    }
    found
}

pub(super) fn load(directory: &Path, definitions: &BTreeMap<i32, Definition>) -> io::Result<StandIns> {
    let rows: Vec<StandIn> = match fs::read(directory.join(STAND_INS)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| invalid(format!("{STAND_INS}: {error}")))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(StandIns::new()),
        Err(error) => return Err(error),
    };
    let mut all = StandIns::new();
    for row in rows {
        // Every item that is not worn has an empty model.
        if row.pack.is_empty() || row.file.is_empty() || row.like.is_empty() {
            return Err(invalid(format!("{STAND_INS}: a row without its \"pack\", \"file\" or \"like\"")));
        }
        // Its usual look is the one of the first item of the game with that model.
        let game = |d: &&Definition| !NEW_IDS.contains(&d.id) && d.model.eq_ignore_ascii_case(&row.like);
        let usual = definitions.values().find(game).ok_or_else(|| invalid("no item of the game wears a pack's \"like\""))?;
        for own in definitions.values().filter(|d| d.model.eq_ignore_ascii_case(&row.file)) {
            all.insert(own.id, (row.pack.clone(), own.looking_like(usual)?));
        }
    }
    Ok(all)
}

impl Definition {
    fn looking_like(&self, other: &Self) -> io::Result<Self> {
        let mut new = self.clone();
        let end = past_model_strings(&new.bytes).ok_or_else(|| invalid("an item without its model strings"))?;
        new.bytes.splice(46..end, other.model_strings());
        new.model.clone_from(&other.model);
        new.texture.clone_from(&other.texture);
        new.tint_alias.clone_from(&other.tint_alias);
        new.default_tint = other.default_tint;
        Ok(new)
    }

    /// The model and texture as an item's record holds them.
    fn model_strings(&self) -> Vec<u8> {
        text(&self.model).chain(text(&self.texture)).collect()
    }

    /// The start of an attachment with this item (`write_npc_attachment`), up to the tint's number.
    fn worn_strings(&self) -> Vec<u8> {
        self.model_strings().into_iter().chain(text(&self.tint_alias)).collect()
    }

    /// The same with the number that an item without a dye has.
    fn worn_undyed(&self) -> Vec<u8> {
        [self.worn_strings(), self.default_tint.to_le_bytes().to_vec()].concat()
    }
}

/// Put the clothes of `to` on instead of those of `from`; a dye stays.
fn change_clothes(bytes: &mut Vec<u8>, from: &Definition, to: &Definition) -> bool {
    // Both, for one wearer may have it dyed. The first leaves nothing that the second finds.
    let undyed = swap(bytes, &from.worn_undyed(), &to.worn_undyed());
    swap(bytes, &from.worn_strings(), &to.worn_strings()) || undyed
}

impl Inventory {
    /// The packs that this player's launcher has put in. Until this is said (a staff tool, a check of
    /// the content) every item is as it is.
    pub(crate) fn set_packs(&mut self, packs: &BTreeSet<String>) {
        self.packs = Some(Arc::new(packs.clone()));
    }

    /// The definition of an item as this player's client is told it.
    pub(super) fn sent(&self, id: i32) -> Option<&Definition> {
        let real = self.content.definitions.get(&id)?;
        let stand_in = self.packs.as_ref().zip(self.content.stand_ins.get(&id));
        Some(match stand_in {
            Some((packs, (pack, like))) if !packs.contains(pack) => like,
            _ => real,
        })
    }

    /// This bag with every item as it is, for what the others are told of this player (`as_seen`).
    pub(crate) fn as_it_is(&self) -> Cow<'_, Self> {
        match self.packs {
            Some(_) if !self.content.stand_ins.is_empty() => Cow::Owned(Self { packs: None, ..self.clone() }),
            _ => Cow::Borrowed(self),
        }
    }

    /// The record of an item as it is, for others to see on this player (`as_seen`).
    pub(crate) fn record_as_it_is(&self, id: i32) -> Option<&[u8]> {
        self.content.definitions.get(&id).map(|definition| definition.bytes.as_slice())
    }

    /// The owner's 35/6 for putting an item on, with the item as it is, for the others.
    pub(crate) fn change_as_it_is(&self, mut packet: Vec<u8>) -> Vec<u8> {
        let item = crate::le::i32(&packet, 12).and_then(|id| self.state.items.iter().find(|item| item.id == id));
        if let Some(id) = item.map(|item| item.definition_id)
            && let Some((real, sent)) = self.content.definitions.get(&id).zip(self.sent(id))
            && !std::ptr::eq(real, sent)
        {
            change_clothes(&mut packet, sent, real);
        }
        packet
    }

    /// A message that shows somebody's clothes, as this player's client can show it: `None` when it can
    /// as it is. An actor with one file missing is not drawn at all, not even its name.
    pub(crate) fn as_seen(&self, inner: &[u8]) -> Option<Vec<u8>> {
        let (named, stand_ins) = (self.packs.as_ref()?, &self.content.stand_ins);
        // 35/1 appearing, 35/6 one piece, 35/7 a whole outfit, 156/3 the portrait; 149/1 inspecting.
        let inspect = inner.starts_with(&[149, 0, 1]);
        if stand_ins.is_empty() || !inspect && !matches!(inner, [35, 0, 1 | 6 | 7, 0, ..] | [156, 0, 3, 0, ..]) {
            return None;
        }
        let missing: BTreeSet<&String> = stand_ins.values().map(|(pack, _)| pack).filter(|pack| !named.contains(*pack)).collect();
        if missing.is_empty() {
            return None;
        }
        let mut last = self.content.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, made)) = last.iter().find(|(packs, real, _)| real == inner && packs.iter().eq(missing.iter().copied())) {
            return made.clone();
        }
        // The picture of a portrait is no text to look in, and its length stands before it.
        let end = if inner.starts_with(&[156, 0]) { crate::fotomat::picture_at(inner)? } else { inner.len() };
        let (look, picture) = inner.split_at(end);
        // The name of each file of a pack begins with the pack's.
        let there = |pack: &&&String| {
            let start = own_start(pack);
            look.windows(start.len()).any(|part| part.eq_ignore_ascii_case(start.as_bytes()))
        };
        let there: BTreeSet<&String> = missing.iter().filter(there).copied().collect();
        let (mut bytes, mut changed) = (look.to_vec(), false);
        for (id, (_, like)) in stand_ins.iter().filter(|(_, (pack, _))| there.contains(pack)) {
            let Some(real) = self.content.definitions.get(id) else { continue };
            changed |= if inspect {
                swap(&mut bytes, &real.model_strings(), &like.model_strings())
            } else {
                change_clothes(&mut bytes, real, like)
            };
        }
        if inspect && changed {
            // The rest of the message is one block with its length before it (`player_radial`).
            let length = (bytes.len() - 16) as u32;
            bytes[12..16].copy_from_slice(&length.to_le_bytes());
        }
        bytes.extend(picture);
        let made = changed.then_some(bytes);
        last.truncate(SEEN - 1);
        last.push_front((missing.into_iter().cloned().collect(), inner.to_vec(), made.clone()));
        made
    }

    /// The same player with another `state`, checked against the content in `directory` as at the login.
    pub(crate) fn reload(&self, directory: &Path, state: super::InventoryState) -> io::Result<Self> {
        Ok(Self { packs: self.packs.clone(), body: self.body, ..Self::load(directory, Some(state))? })
    }
}
