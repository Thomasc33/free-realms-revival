//! Player reports (`osfr_tools::player_reports`), on a server started with `--player-reports FILE`.
//! Without it nothing is remembered, and a report gets no answer.
use super::*;
use osfr_tools::player_reports::{self as reports, Book, Kind, LIMITS, Outcome, Person, Request};

/// Shared by every staged copy of the world: a message that is rolled back does not take a report back.
pub(super) type Reports = Option<Arc<Mutex<Book>>>;

/// An unusable file turns reports off, never the server.
pub(super) fn open(file: &Path) -> Reports {
    match Book::open(file, LIMITS.clone(), osfr_tools::moderation::unix_now()) {
        Ok(book) => Some(Arc::new(Mutex::new(book))),
        Err(error) => {
            event(json!({"event":"player_reports_unavailable","reason":error.to_string()}));
            None
        }
    }
}

fn with<T>(reports: &Reports, work: impl FnOnce(&mut Book, u64) -> T) -> Option<T> {
    let mut book = reports.as_ref()?.lock().unwrap_or_else(|error| error.into_inner());
    Some(work(&mut book, osfr_tools::moderation::unix_now()))
}

/// The words as they were written, for whoever is sent them.
pub(super) fn heard(world: &SharedWorld, speaker: &ChatSession, channel: ChatChannel, text: &str, sessions: &[u64]) {
    with(&world.reports, |book, now| {
        let listeners = sessions.iter().filter_map(|id| Some(world.players.get(SessionId(*id))?.character_guid));
        let channel = format!("{channel:?}").to_lowercase();
        book.heard(listeners, (speaker.character_guid, &speaker.name.display_name()), &channel, text, now);
    });
}

pub(super) fn tick(world: &SharedWorld) {
    with(&world.reports, Book::tick);
}

/// `None` leaves the message to the others. A muted player may report too.
pub(super) fn route(session: &Session, inner: &[u8], world: &SharedWorld) -> Option<Vec<Delivery>> {
    let request = reports::parse(inner)?;
    // Only somebody in the world has a name here.
    let me = world.chat_session(session.id)?;
    let from = Person { character: me.character_guid, name: me.name.display_name() };
    let here = |guid: u64| Some(world.chat_session(*world.active_sessions.get(&guid)?)?.name.display_name());
    let reply = with(&world.reports, |book, now| match request {
        Request::Ask => reports::yes(),
        Request::Bad(guid) => reports::answer(guid, Outcome::Unreadable),
        Request::About { guid, kind, words } => {
            reports::answer(guid, book.take(session.account_guid, from, guid, here(guid), kind, words, now))
        }
        Request::Named(name) => {
            let online = || world.active_sessions.keys().copied().find(|guid| here(*guid).is_some_and(|here| here.eq_ignore_ascii_case(&name)));
            let guid = book.speaker(from.character, &name, now).or_else(online);
            let outcome = guid.map_or(Outcome::Unknown, |guid| {
                book.take(session.account_guid, from, guid, here(guid), Kind::NotSaid, String::new(), now)
            });
            osfr_tools::chat::system(&outcome.line(&name))
        }
    });
    let reply = reply.map(|bytes| Delivery { recipient: session.id, bytes: wrap_application(&bytes) });
    Some(reply.into_iter().collect())
}
