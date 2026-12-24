//! A failed save ends the session. This keeps the cause, so that the person who runs the server is
//! told whose changes were lost and why. The client is sent nothing.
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

/// `game_store::save`, with its error marked.
pub(super) fn save(path: &Path, snapshot: &osfr_tools::game_store::Snapshot) -> io::Result<()> {
    osfr_tools::game_store::save(path, snapshot).map_err(marked)
}

fn marked(error: io::Error) -> io::Error {
    io::Error::new(error.kind(), SaveFailed(error))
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

impl Server {
    /// End a session because of `error`, and remember when that was a failed save.
    pub(super) fn end_failed(&mut self, key: SessionKey, mut session: Session, error: &(dyn Error + 'static)) {
        if let Some(kind) = kind(error) {
            session.fail_save(kind.into());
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

/// The log event for the end of a session with a failed save. The cause names no path.
pub(super) fn lost_changes(session: &Session, cause: io::ErrorKind) -> serde_json::Value {
    let name = session.social_identity.as_ref().map(|identity| identity.name.display());
    json!({"event":"character_save_failed","guid":session.character_guid,"character":name,"cause":words(cause)})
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
}
