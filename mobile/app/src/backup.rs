//! The player's world in the phone's own backup, and what a phone does with one that came from there.
//!
//! ```text
//! solo/           the live world and this phone's keys: marked, so that backups leave it out
//!   device/mark   the same words as in the keychain item that never leaves this phone
//!   which         the player has to say which world goes on: the one here or the sealed one
//!   sealed        the revisions that the newest sealed file may have, if this world was sealed last
//!   refused       the server's loaders did not take the world at the last start, or it let nobody in
//!   started       the revision that was sealed when the server started, until a character has entered
//!   server        the release of the server that last had the world, noted once a copy from before it is kept
//! backup/         goes into the backup
//!   world.frworld, before.frworld    one sealed file each, see `savesync::Sealed`
//!   entered       which of the two a character last really entered; it stays until a later one is entered
//!   aside/        sealed files that nothing could read yet; tried again at every start
//!   earlier/      the worlds that others replaced; `solo/state-backups` leads here
//! ```
//! The mark on `solo` is only advice to the system, so nothing relies on it: a world that came along
//! is told by the keychain item, and then its keys and its history no longer count. An older one that came
//! back to the same phone is told by `sealed`, which is as old as the world beside it.
use crate::transfer::{loads, open, server_release};
use freerealms_net::{Solo, SoloConfig};
use savesync::{Device, Error, Result, Sealed, Snapshot, Version, World};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const FOLDER: &str = "backup";
const EARLIER: &str = "earlier";
const WHICH: &str = "which";
const LAST: &str = "sealed";
const REFUSED: &str = "refused";
const STARTED: &str = "started";
const SERVER: &str = "server";
/// A copy of the running world, for the moment that sealing takes.
const COPY: &str = "sealing";
/// Android makes no online backup at all of an app that has more than this, and tells nobody.
const ANDROID_TAKES: u64 = 25_000_000;

/// What this phone calls itself.
static NAME: OnceLock<String> = OnceLock::new();

pub fn device_name() -> &'static str {
    NAME.get().map_or("", String::as_str)
}

/// Before anything opens the world in `solo`. `mark` is what the keychain item says, or empty when the
/// keychain gave no answer: then nothing is concluded from it.
pub fn arrive(solo: &Path, mark: &str, name: &str) -> Result<()> {
    let _ = NAME.set(name.to_owned());
    let earlier = solo.with_file_name(FOLDER).join(EARLIER);
    fs::create_dir_all(&earlier)?;
    lead_to(&solo.join("state-backups"), &earlier)?;
    let (known, whether) = (solo.join("device/mark"), solo.join(WHICH));
    if mark.is_empty() || fs::read(&known).is_ok_and(|known| known == mark.as_bytes()) {
        if sealed_later(solo) {
            log::warn!("the world here is not the one that was sealed last");
            fs::write(&whether, "")?;
        }
        return Ok(());
    }
    // The app as it was before there were backups: it never sealed anything, nor did it leave a mark.
    if !known.exists() && !whether.exists() && !Sealed::new(&solo.with_file_name(FOLDER)).any() {
        fs::create_dir_all(solo.join("device"))?;
        return Ok(fs::write(known, mark)?);
    }
    // Another phone, or this one without its keychain item, which looks the same.
    log::warn!("this phone is new to the world here");
    fs::create_dir_all(solo)?;
    fs::write(&whether, "")?;
    match fs::remove_dir_all(solo.join("device")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    World::open(solo, nobody()?, None)?.forget_history()?;
    // Last, so that a start that is cut off does all of it again.
    fs::create_dir_all(solo.join("device"))?;
    Ok(fs::write(known, mark)?)
}

/// Whether the newest sealed file is not from the world here as it is: an older one came back from somewhere.
fn sealed_later(solo: &Path) -> bool {
    let Ok(last) = fs::read_to_string(solo.join(LAST)) else { return false };
    let sealed = Sealed::new(&solo.with_file_name(FOLDER));
    // A damaged file says nothing about the world here, and the one before it is older by itself.
    !sealed.newest_is_damaged()
        && matches!(sealed.newest(), Ok(Some(newest)) if !last.lines().any(|known| known == newest.header().revision.to_string()))
}

/// For work that no login key matters to.
fn nobody() -> Result<Device> {
    Ok(Device { name: device_name().into(), server: server_release()?, login_key: [0; 32] })
}

/// Make `link` lead to `folder`, with what was in it before there were backups. The path is a relative
/// one: the app's own folder has another name on every phone.
fn lead_to(link: &Path, folder: &Path) -> io::Result<()> {
    if fs::read_link(link).is_ok() {
        return Ok(());
    }
    if link.is_dir() {
        for entry in fs::read_dir(link)? {
            let entry = entry?;
            fs::rename(entry.path(), folder.join(entry.file_name()))?;
        }
        fs::remove_dir(link)?;
    }
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(Path::new("..").join(FOLDER).join(EARLIER), link)?;
    Ok(())
}

fn beside(config: &SoloConfig, name: &str) -> PathBuf {
    config.state.with_file_name(name)
}

fn folder(config: &SoloConfig) -> Option<PathBuf> {
    Some(config.state.parent()?.with_file_name(FOLDER)).filter(|folder| folder.is_dir())
}

/// The sealed files. None on a computer, whose player keeps their own backups.
pub fn of(config: &SoloConfig) -> Option<Sealed> {
    folder(config).map(|folder| Sealed::new(&folder))
}

/// Whether the player still has to say which world goes on.
pub fn undecided(config: &SoloConfig) -> bool {
    beside(config, WHICH).exists()
}

pub fn decided(config: &SoloConfig) {
    if let Err(error) = fs::remove_file(beside(config, WHICH))
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("the question about the backup may come again: {error}");
    }
}

/// The player goes on with another world than the sealed one, which joins the earlier worlds. What cannot
/// be read is kept, and tried again at every start.
pub fn give_way(config: &SoloConfig, world: &World) -> Result<()> {
    let Some(sealed) = of(config) else { return Ok(()) };
    sealed.set_aside()?;
    decided(config);
    hand_over(config, world);
    Ok(())
}

/// Bring what was set aside to the earlier worlds, where the player finds it. If there is no room it waits
/// where it is: a direct move to a new phone takes it along, the backup in the cloud does not.
pub fn hand_over(config: &SoloConfig, world: &World) {
    let Some(sealed) = of(config) else { return };
    if let Err(error) = sealed.hand_over(|kept| world.keep(kept)) {
        log::warn!("a sealed world waits for its place among the earlier ones: {error}");
    }
}

#[derive(Clone, Copy, PartialEq)]
enum When {
    Start,
    Running,
    Stopped,
}

/// Seal `world`. The one that was sealed last is kept if this is no later state of it, or if somebody lost
/// their save since then: that is the answer.
fn put(config: &SoloConfig, sealed: &Sealed, world: &Snapshot, when: When) -> Result<Vec<String>> {
    let present = match sealed.newest() {
        Err(Error::Damaged(_)) => None,
        present => present?,
    };
    let mut lost = Vec::new();
    let mut last = world.header().revision.to_string();
    if let Some(present) = &present {
        lost = world.without_by_name(present)?;
        if !lost.is_empty() && when == When::Stopped {
            // Nobody would read it now. The next start says it.
            return Ok(Vec::new());
        }
        // The world is sealed when it is left and when it stops. So at a start it is as it was sealed, unless
        // the app was cut off, or some of its files are older ones: nothing tells these two apart.
        let (now, before) = (world.header(), present.header());
        let other = when == When::Start && !now.same_saves(before) && !now.replaces(before);
        if other || !lost.is_empty() {
            sealed.copy_aside(present)?;
        }
        last = format!("{last}\n{}", before.revision);
    }
    // First, with both: whichever file is there after a cut is then known.
    let (note, fresh) = (beside(config, LAST), beside(config, "sealed.new"));
    fs::write(&fresh, last)?;
    fs::rename(&fresh, &note)?;
    sealed.put(world)?;
    Ok(lost)
}

/// Whether the server's own loaders take `world`, whose files are in `state`. One that they refuse must not push
/// out the sealed one. They look at less than the server does when a character enters, so what was really entered
/// is noted as well ([`entered`]) and stays. What a server saves that took the world at its start is not read again:
/// the player is leaving the app then.
fn playable(config: &SoloConfig, sealed: &Sealed, world: &Snapshot, state: &Path, when: When) -> Result<()> {
    let known = match when {
        // Another release may refuse what the one before it took.
        When::Start => matches!(sealed.newest(), Ok(Some(newest))
            if newest.header().same_saves(world.header()) && newest.header().server == world.header().server),
        When::Running | When::Stopped => !refused(config),
    };
    let note = beside(config, REFUSED);
    if !known && let Err(why) = loads(config.content.clone())(state) {
        log::error!("the server does not take the world: {why}");
        fs::write(&note, "")?;
        keep_entered(sealed);
        return Err(Error::Refused("The game cannot load it, so the backup keeps the one before.".into()));
    }
    // That nobody got in stays true after the server has stopped.
    match (when == When::Start).then(|| fs::remove_file(&note)) {
        Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Whether the world here could not be played at the last start.
pub fn refused(config: &SoloConfig) -> bool {
    beside(config, REFUSED).exists()
}

/// The server started and refused to load the character, whatever its loaders said here. Never for one that only took
/// too long: the player is then offered an older world.
pub fn not_let_in(config: &SoloConfig) {
    note_refused(config);
    if let Some(sealed) = of(config) {
        keep_entered(&sealed);
    }
}

/// Another character may still get in, and then the last good state of this one gives way in the backup. The next
/// start puts it with the earlier worlds.
fn keep_entered(sealed: &Sealed) {
    if let Some(entered) = sealed.entered()
        && let Err(error) = sealed.copy_aside(&entered)
    {
        log::error!("the last world that was entered is not with the earlier ones: {error}");
    }
}

/// From now on the last world that was entered is offered, not the newest.
pub(crate) fn note_refused(config: &SoloConfig) {
    if let Err(error) = fs::write(beside(config, REFUSED), "") {
        log::warn!("the backup's world is not offered: {error}");
    }
}

/// A character stands in the own world: as it was sealed at the start of the server, it can be played.
pub fn entered(config: &SoloConfig) {
    let Some(sealed) = of(config) else { return };
    // The server may have repaired what its loaders refused.
    let _ = fs::remove_file(beside(config, REFUSED));
    let started = beside(config, STARTED);
    // None if this start sealed nothing, or if it is noted already.
    let Some(revision) = fs::read_to_string(&started).ok().and_then(|text| text.parse().ok()) else { return };
    match sealed.enter(revision) {
        Ok(_) => drop(fs::remove_file(started)),
        Err(error) => log::warn!("the backup does not know that its world can be played: {error}"),
    }
}

/// The sealed world to go on with: the newest, or after a start that let nobody in the last one that was entered.
pub fn offered(config: &SoloConfig, sealed: &Sealed) -> Result<Option<Snapshot>> {
    match refused(config).then(|| sealed.entered()).flatten() {
        Some(entered) => Ok(Some(entered)),
        None => sealed.newest(),
    }
}

/// What the player reads then.
pub(crate) const UNREAD: &str = "The app cannot read your world, so it was not started, and nothing in it was changed. Look under \"Your world\" and \"Earlier worlds\" for a copy.";

/// The world here cannot be read, whatever the disk does: `savesync` counts the same as unreadable.
fn damaged(error: &Error) -> bool {
    matches!(error, Error::Unfinished | Error::Damaged(_) | Error::NoLocalPlayer | Error::SaveMissing(_) | Error::UnknownFile(_))
}

/// Before the server of a new release has the world for the first time: keep it as the old one left it, with the earlier
/// worlds. Without that copy the server must not start, since the older one could not read what it saves. The PC keeps
/// only each save's last state, but there the player can also go back to the older program.
pub fn before_upgrade(config: &SoloConfig) -> std::result::Result<(), String> {
    let Some(sealed) = of(config) else { return Ok(()) };
    let keep = || {
        let (mine, note) = (server_release()?, beside(config, SERVER));
        let last = fs::read_to_string(&note).ok().and_then(|text| text.parse::<Version>().ok());
        if last == Some(mine) {
            return Ok(());
        }
        // The first apps left no note. What they sealed names their release.
        let same_minor = |theirs: Version| mine.plays(theirs) && theirs.plays(mine);
        if !last.is_some_and(same_minor) {
            match open(config, "", false)?.look() {
                Ok(Some(now)) => {
                    let newest = sealed.newest().ok().flatten().filter(|newest| newest.header().same_saves(now.header()));
                    if !newest.as_ref().is_some_and(|newest| same_minor(newest.header().server)) {
                        sealed.copy_aside(newest.as_ref().unwrap_or(&now))?;
                        log::info!("the world is kept as it was before this release");
                    }
                }
                Ok(None) => {}
                // Nothing whole is there to keep, but what was sealed last is. The server mends some of this, and
                // the start says the rest. Without a note: what it makes of the world is looked at the next time.
                Err(error) if damaged(&error) => {
                    match sealed.newest() {
                        Ok(Some(newest)) if !same_minor(newest.header().server) => sealed.copy_aside(&newest)?,
                        Ok(_) => {}
                        Err(unread) => log::warn!("the backup cannot be kept before this release: {unread}"),
                    }
                    return if matches!(error, Error::Unfinished | Error::SaveMissing(_)) { Ok(()) } else { Err(error) };
                }
                Err(error) => return Err(error),
            }
        }
        fs::create_dir_all(note.parent().expect("it is in a folder"))?;
        Ok(fs::write(note, mine.to_string())?)
    };
    keep().map_err(|error: Error| {
        log::error!("no copy from before the update: {error}");
        if damaged(&error) {
            return UNREAD.into();
        }
        let why = if is_full(&error.to_string()) { "There is no space left on this device." } else { "A file could not be read or written." };
        format!("Your world was not started, because this version of the app must keep a copy of it first. {why} Your world is as it was.")
    })
}

/// The world as it is before the server starts, with its exact history: also after a transfer. The game
/// goes on whatever comes of it. An error is a line for the player.
pub fn before_start(config: &SoloConfig) -> std::result::Result<(), String> {
    let Some(sealed) = of(config) else { return Ok(()) };
    let _ = fs::remove_dir_all(beside(config, COPY));
    let _ = fs::remove_file(beside(config, STARTED));
    let seal = || {
        let world = open(config, "", false)?;
        let known = world.known();
        if let Ok(Some(now)) = &known {
            playable(config, &sealed, now, &config.state, When::Start)?;
        }
        // Nobody chose the sealed world, or the player begins anew.
        if undecided(config) || world.account()?.is_none() {
            give_way(config, &world)?;
        }
        let lost = match known {
            Ok(Some(now)) => put(config, &sealed, &now, When::Start).inspect(|_| {
                let revision = sealed.newest().ok().flatten().map(|newest| newest.header().revision.to_string());
                if let Some(Err(error)) = revision.map(|revision| fs::write(beside(config, STARTED), revision)) {
                    log::warn!("whether this world can be played will not be known: {error}");
                }
            }),
            // The server repairs that when it starts, and the player's next leaving seals it.
            Ok(None) | Err(Error::Unfinished) => Ok(Vec::new()),
            // The only one with a save lost it, and the server begins a new one. That is sealed next.
            Err(Error::SaveMissing(who)) => match sealed.newest() {
                Ok(Some(present)) => sealed.copy_aside(&present).map(|()| vec![who]),
                _ => Err(Error::SaveMissing(who)),
            },
            Err(error) => Err(error),
        };
        hand_over(config, &world);
        lost
    };
    told(seal()).and_then(|()| taken(config))
}

/// The world as the server left it, so that the next start finds it as it was sealed.
pub fn after_stop(config: &SoloConfig) {
    let Some(sealed) = of(config) else { return };
    let seal = || match open(config, "", false)?.look()? {
        Some(world) => {
            playable(config, &sealed, &world, &config.state, When::Stopped)?;
            put(config, &sealed, &world, When::Stopped)
        }
        None => Ok(Vec::new()),
    };
    let _ = told(seal());
}

/// The world as it is now, with the server running on it, when the player leaves the app.
pub fn while_running(config: &SoloConfig, solo: &Solo) -> std::result::Result<(), String> {
    let Some(sealed) = of(config) else { return Ok(()) };
    let copy = beside(config, COPY);
    let seal = || {
        match fs::remove_dir_all(&copy) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        solo.save_copy(&copy.join("state")).map_err(|error| Error::Io(io::Error::other(error)))?;
        match World::open(&copy, nobody()?, None)?.look()? {
            Some(world) => {
                playable(config, &sealed, &world, &copy.join("state"), When::Running)?;
                put(config, &sealed, &world, When::Running)
            }
            None => Ok(Vec::new()),
        }
    };
    let sealed = told(seal());
    let _ = fs::remove_dir_all(&copy);
    sealed.and_then(|()| taken(config))
}

/// Whether the phone takes what is sealed.
fn taken(config: &SoloConfig) -> std::result::Result<(), String> {
    match folder(config).filter(|_| cfg!(target_os = "android")) {
        Some(folder) => within(&folder, ANDROID_TAKES),
        None => Ok(()),
    }
}

/// Whether the files in `folder` have at most `most` bytes. Its folders do not count: Android's online
/// backup leaves them out.
fn within(folder: &Path, most: u64) -> std::result::Result<(), String> {
    let sizes = fs::read_dir(folder).and_then(|all| {
        let files = all.map(|entry| entry?.metadata());
        files.map(|file| file.map(|file| if file.is_file() { file.len() } else { 0 })).sum::<io::Result<u64>>()
    });
    let has = match sizes {
        Ok(has) if has <= most => return Ok(()),
        Ok(has) => has,
        Err(error) => return told(Err(error.into())),
    };
    log::error!("too large for the backup: {has} bytes");
    let mb = |bytes: u64| bytes.div_ceil(1_000_000);
    Err(format!(
        "Your world is not in this device's online backup. Android takes at most {} MB, and your world and its older copy have {} MB.",
        mb(most),
        mb(has)
    ))
}

/// Log why nothing was sealed, and say that, or who lost their save, in words for the player.
fn told(done: Result<Vec<String>>) -> std::result::Result<(), String> {
    let why = match done {
        Ok(lost) => {
            return match lost.as_slice() {
                [] => Ok(()),
                [who] => Err(format!("The save of {who} is missing. The world that still had it is under Earlier worlds.")),
                [who, more @ ..] => {
                    Err(format!("The saves of {who} and {} more are missing. The world that still had them is under Earlier worlds.", more.len()))
                }
            };
        }
        Err(Error::Io(error)) if is_full(&error.to_string()) => "There is no space left on this device.".into(),
        Err(Error::Refused(why)) => why,
        Err(Error::Io(_) | Error::TimedOut) => "A file could not be written.".into(),
        Err(error) => error.to_string(),
    };
    log::error!("the backup keeps the world it had: {why}");
    Err(format!("This device's backup did not get your world as it is now. {}", why.chars().take(160).collect::<String>()))
}

pub(crate) fn is_full(error: &str) -> bool {
    error.contains("No space left") || error.contains("os error 28")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_world_too_large_for_android_is_told() {
        let folder = std::env::temp_dir().join(format!("fr-backup-size-{}", std::process::id()));
        fs::create_dir_all(folder.join(EARLIER)).unwrap();
        fs::write(folder.join("world.frworld"), [0; 60]).unwrap();
        fs::write(folder.join("before.frworld"), [0; 40]).unwrap();
        fs::write(folder.join(EARLIER).join("old"), [0; 500]).unwrap();
        let (fits, large) = (within(&folder, 100), within(&folder, 99));
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(fits, Ok(()));
        assert!(large.unwrap_err().contains("Android takes at most"));
    }
}
