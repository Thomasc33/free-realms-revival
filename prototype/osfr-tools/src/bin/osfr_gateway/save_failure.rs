//! A failed save ends the session. This keeps the cause, so that the person who runs the server is
//! told whose changes were lost and why. The player is told too, before the connection goes silent: the
//! client itself only says, much later, that it was disconnected.
use super::*;
use std::error::Error;

/// Marks an error as a failed save; it reads like the error it holds.
#[derive(Debug)]
struct SaveFailed(io::Error);

impl std::fmt::Display for SaveFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl Error for SaveFailed {}

/// `game_store::save`, with its error marked and its time watched (`slow_saves`).
pub(super) fn save(path: &Path, snapshot: &osfr_tools::game_store::Snapshot) -> io::Result<()> {
    save_as("character", path, snapshot)
}

/// [`save`] under another kind, a word for the log.
pub(super) fn save_as(kind: &'static str, path: &Path, snapshot: &osfr_tools::game_store::Snapshot) -> io::Result<()> {
    timed(kind, || osfr_tools::game_store::save(path, snapshot)).map_err(marked)
}

pub(super) fn marked(error: io::Error) -> io::Error {
    io::Error::new(error.kind(), SaveFailed(error))
}

/// The error as one that a session can keep (`Session::fail`).
pub(super) fn keepable(error: Box<dyn Error>) -> io::Error {
    error.downcast::<io::Error>().map_or_else(|error| io::Error::other(error.to_string()), |error| *error)
}

/// Mark any other failed write of a commit (friends, guild, chat settings, gifts).
pub(super) fn mark(error: Box<dyn Error>) -> Box<dyn Error> {
    match error.downcast::<io::Error>() {
        Ok(error) if kind(&*error).is_none() => marked(*error).into(),
        Ok(error) => error,
        Err(error) => error,
    }
}

fn kind(error: &(dyn Error + 'static)) -> Option<io::ErrorKind> {
    let error = error.downcast_ref::<io::Error>()?;
    error.get_ref()?.is::<SaveFailed>().then(|| error.kind())
}

/// On the player's screen and in chat (77/2).
pub(super) const NOTICE: &str = "The server could not save your character, so it ended your visit. \
    What you did last may be lost. Log in again, and tell the owner of this server if it happens again.";

/// The same with the reason, where the player can tell the owner what to do.
const NOTICE_FULL: &str = "The disk of the computer that runs this world is full, so your character could not be saved \
    and your visit ended. What you did last may be lost. If it is not yours, ask the host to free some space. Then log in again.";

fn notice(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => NOTICE_FULL,
        _ => NOTICE,
    }
}

impl Server {
    /// End a session because of `error`, and remember when that was a failed save.
    pub(super) fn end_failed(&mut self, key: SessionKey, mut session: Session, error: &(dyn Error + 'static)) {
        if let Some(kind) = kind(error) {
            session.fault = Some(marked(kind.into()));
            // Sent once, without the resends of a live session. The client may be gone already.
            let now_ms = self.start.elapsed().as_millis() as u64;
            if session.selected_character
                && session.queue_shared_message(&wrap_application(&osfr_tools::chat::broadcast(notice(kind)))).is_ok()
            {
                let _ = session.flush(&self.socket, now_ms);
            }
        }
        self.end_session(key, session, &error.to_string());
    }
}

/// Use the current document, not the disconnecting session's old gameplay. A pose from another zone
/// is dropped: a zone change was saved, then a later write failed, and the file is the newer truth.
pub(super) fn retry_placement(path: &Path, pose: &CharacterState) -> io::Result<()> {
    let mut current = osfr_tools::game_store::read_snapshot(path)?;
    if current.character.guid != pose.guid || current.character.zone_id != pose.zone_id {
        return Ok(());
    }
    current.character = pose.clone();
    save(path, &current)
}

impl Session {
    /// A move somebody else made for this player (staff, the end of a party) was not committed. When
    /// a save failed, the session ends as after its own message; the maker only gets an answer.
    pub(super) fn fail_unsaved(&mut self, error: Box<dyn Error>) {
        if kind(&*error).is_some() {
            self.fail(keepable(error));
        }
    }
}

/// The log event for the end of a session, if a save failed. The cause names no path.
pub(super) fn lost_changes(session: &Session) -> Option<serde_json::Value> {
    let cause = kind(session.fault.as_ref()?)?;
    Some(json!({
        "event":"character_save_failed","guid":session.character_guid,
        "character":name_of(session),"cause":words(cause)
    }))
}

pub(super) fn name_of(session: &Session) -> Option<String> {
    session.social_identity.as_ref().map(|identity| identity.name.display())
}

/// A reason for the log; one that might name a file is left out.
pub(super) fn without_path(reason: &str) -> &str {
    if reason.contains(['/', '\\']) { "internal_error" } else { reason }
}

fn words(cause: io::ErrorKind) -> String {
    use io::ErrorKind::{PermissionDenied, QuotaExceeded, ReadOnlyFilesystem, StorageFull};
    match cause {
        StorageFull | QuotaExceeded => "the disk is full".into(),
        PermissionDenied => "no permission to write the file".into(),
        ReadOnlyFilesystem => "the disk is read-only".into(),
        other => other.to_string(),
    }
}

#[test]
fn a_failed_save_is_told_from_other_errors_and_keeps_its_cause() {
    let full = || io::Error::from(io::ErrorKind::StorageFull);
    let saved: Box<dyn Error> = mark(full().into());
    assert_eq!(kind(&*saved), Some(io::ErrorKind::StorageFull));
    assert_eq!(saved.to_string(), full().to_string(), "the session's own reason reads as before");
    assert_eq!(kind(&*mark(saved)), Some(io::ErrorKind::StorageFull), "marked once");
    assert_eq!(kind(&full()), None, "a network error is no failed save");
    assert_eq!(words(io::ErrorKind::StorageFull), "the disk is full");
    assert!(notice(io::ErrorKind::StorageFull).contains("disk") && notice(io::ErrorKind::PermissionDenied) == NOTICE);
}
