//! Compare this device's world with another place, then act. Two worlds are never merged.
use crate::{Error, Header, Id, Replace, Result, Snapshot, World, world::Imported};

/// A place that can hold worlds: another device, a folder, later a service.
pub trait Transport {
    /// The newest revisions there. More than one means they grew apart. [`Error::UnreadableThere`]
    /// if the world there cannot be read but may be replaced.
    fn heads(&mut self) -> Result<Vec<Header>>;
    fn fetch(&mut self, revision: &Id) -> Result<Snapshot>;
    /// Must refuse, or keep both, when what is there is not among the ancestors.
    fn store(&mut self, world: &Snapshot) -> Result<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// No world on either side.
    Nothing,
    UpToDate,
    /// This device is ahead, or the world there cannot be read: then its player decides.
    Send(Header),
    /// The other side is ahead. `mine` is what it continues, if anything.
    Receive { mine: Option<Header>, theirs: Header },
    /// Each has progress the others lack: show all, let the player choose. Without `mine` there are
    /// several there, or the world here cannot be read, and [`World::snapshot`] says why. That one goes
    /// to the backups if the player takes another.
    Choose { mine: Option<Header>, theirs: Vec<Header> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Mine,
    Theirs(Id),
}

#[derive(Debug)]
pub enum Done {
    Nothing,
    Sent,
    /// `untold` is set when this device has the chosen world but the other side could not be told;
    /// the next sync does that.
    Received { imported: Imported, untold: Option<Error> },
}

pub fn plan(world: &World, there: &mut dyn Transport) -> Result<Plan> {
    let (mine, broken) = match world.snapshot() {
        Ok(mine) => (mine.map(|mine| mine.header), None),
        Err(error) if error.unreadable() => (None, Some(error)),
        Err(error) => return Err(error),
    };
    let theirs = match (there.heads(), &mine) {
        // Its player is asked, and hears why.
        (Err(Error::UnreadableThere(_)), Some(mine)) => return Ok(Plan::Send(mine.clone())),
        (theirs, _) => theirs?,
    };
    if let Some(error) = broken {
        if theirs.is_empty() {
            return Err(error);
        }
        for theirs in &theirs {
            world.accepts(theirs)?;
        }
        return Ok(Plan::Choose { mine: None, theirs });
    }
    let same = |theirs: &Header| mine.as_ref().is_some_and(|mine| mine.revision == theirs.revision);
    let up_to_date = theirs.iter().any(same);
    let mut news: Vec<Header> =
        theirs.into_iter().filter(|theirs| !same(theirs) && !mine.as_ref().is_some_and(|mine| mine.replaces(theirs))).collect();
    for theirs in &news {
        world.accepts(theirs)?;
    }
    let ahead = |theirs: &Header| mine.as_ref().is_none_or(|mine| theirs.replaces(mine));
    if news.len() == 1 && ahead(&news[0]) {
        return Ok(Plan::Receive { mine, theirs: news.remove(0) });
    }
    Ok(match (mine, news.is_empty()) {
        (None, true) => Plan::Nothing,
        (Some(_), true) if up_to_date => Plan::UpToDate,
        (Some(mine), true) => Plan::Send(mine),
        (mine, false) => Plan::Choose { mine, theirs: news },
    })
}

/// Do what `seen` says. It is worked out again first: if anything moved since the player looked,
/// nothing happens and the answer is [`Error::Changed`].
pub fn carry_out(world: &World, there: &mut dyn Transport, seen: &Plan, choice: Option<Choice>) -> Result<Done> {
    let plan = plan(world, there)?;
    if plan != *seen {
        return Err(Error::Changed);
    }
    match plan {
        Plan::Nothing | Plan::UpToDate => Ok(Done::Nothing),
        Plan::Send(mine) => {
            send(world, there, &mine.revision)?;
            Ok(Done::Sent)
        }
        Plan::Receive { theirs, .. } => {
            let theirs = fetch(there, &theirs.revision)?;
            Ok(Done::Received { imported: world.import(&theirs, Replace::IfNewer)?, untold: None })
        }
        Plan::Choose { mine, theirs } => {
            // All are fetched before anything changes, so none of them can be lost.
            let mut all = theirs.iter().map(|theirs| fetch(there, &theirs.revision)).collect::<Result<Vec<_>>>()?;
            match choice.ok_or(Error::NeedsChoice)? {
                Choice::Mine if mine.is_none() => Err(Error::NoWorld),
                Choice::Mine => {
                    let mine = world.keep_mine(&all)?;
                    there.store(&mine)?;
                    Ok(Done::Sent)
                }
                Choice::Theirs(id) => {
                    let at = all.iter().position(|theirs| theirs.header.revision == id).ok_or(Error::Changed)?;
                    let chosen = all.swap_remove(at);
                    let imported = world.import(&chosen, Replace::Chosen)?;
                    // The other side learns the choice: this revision replaces everything there.
                    let untold = world.keep_mine(&all).and_then(|settled| there.store(&settled)).err();
                    Ok(Done::Received { imported, untold })
                }
            }
        }
    }
}

fn send(world: &World, there: &mut dyn Transport, revision: &Id) -> Result<()> {
    let mine = world.snapshot()?.ok_or(Error::NoWorld)?;
    if mine.header.revision != *revision {
        return Err(Error::Changed);
    }
    there.store(&mine)
}

fn fetch(there: &mut dyn Transport, revision: &Id) -> Result<Snapshot> {
    let found = there.fetch(revision)?;
    if found.header.revision == *revision { Ok(found) } else { Err(Error::Changed) }
}
