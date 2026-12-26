//! Player reports (`osfr_tools::player_reports`), on a server started with `--player-reports FILE`.
//! Without it nothing is remembered, and a report gets no answer.
use super::*;
use osfr_tools::player_reports::{self as reports, Book, Kind, LIMITS, Outcome, Person, Request, Someone};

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

/// Before anybody can join.
pub(super) fn keep_numbers(launch: &launch::Launch) {
    let (Some(file), Some(accounts)) = (&launch.player_reports, &launch.options.account_store) else { return };
    if let Err(error) = reports::keep_numbers(file, accounts) {
        event(json!({"event":"player_reports_numbers_unchecked","reason":error.to_string()}));
    }
}

fn with<T>(reports: &Reports, work: impl FnOnce(&mut Book, u64) -> T) -> Option<T> {
    let mut book = reports.as_ref()?.lock().unwrap_or_else(|error| error.into_inner());
    Some(work(&mut book, osfr_tools::moderation::unix_now()))
}

/// The words as they were written, for whoever is sent them.
pub(super) fn heard(world: &SharedWorld, account: u64, speaker: &ChatSession, channel: ChatChannel, text: &str, sessions: &[u64]) {
    with(&world.reports, |book, now| {
        let listeners = sessions.iter().filter_map(|id| Some(world.players.get(SessionId(*id))?.character_guid));
        let private = matches!(channel, ChatChannel::Tell | ChatChannel::Whisper);
        let channel = format!("{channel:?}").to_lowercase();
        let who = Someone { account, person: Person { character: speaker.character_guid, name: speaker.name.display_name() } };
        book.heard(listeners, &who, private, &channel, text, now);
    });
}

pub(super) fn tick(world: &SharedWorld) {
    with(&world.reports, Book::tick);
}

/// `None` leaves the message to the others. A muted player may report too.
pub(super) fn route(session: &Session, inner: &[u8], world: &SharedWorld) -> Option<Vec<Delivery>> {
    let request = reports::parse(inner)?;
    // Only somebody in the world has a name here.
    let someone = |id: SessionId| {
        let one = world.chat_session(id)?;
        let person = Person { character: one.character_guid, name: one.name.display_name() };
        Some(Someone { account: world.chat_sessions.get(&id)?.account, person })
    };
    let from = someone(session.id)?;
    let here = |guid: u64| someone(*world.active_sessions.get(&guid)?);
    let reply = with(&world.reports, |book, now| match request {
        Request::Ask => reports::yes(),
        Request::Bad(number, guid) => reports::answer(number, guid, Outcome::Unreadable),
        Request::About { number, guid, kind, words } => {
            reports::answer(number, guid, book.take(from, guid, here(guid), kind, words, now))
        }
        Request::House => {
            let visited = session.gateway.gameplay().and_then(|gameplay| {
                gameplay.visit_catalog()?.lot(gameplay.visiting_house()?).ok()
            });
            let Some(lot) = visited else {
                let line = "Your report was not kept: visit the house you want to report first.";
                return osfr_tools::chat::system(line);
            };
            // A house can be visited while its owner is away.
            let owner = here(lot.owner_guid).or_else(|| {
                let away = world.friend_store.as_ref()?.identity(lot.owner_guid)?;
                let person = Person { character: away.character_guid, name: away.name.display() };
                Some(Someone { account: away.account_id, person })
            });
            let name = owner.as_ref().map_or("the owner".into(), |owner| owner.person.name.clone());
            let words = match lot.options.name.as_str() {
                "" => format!("About their house {}.", lot.lot_guid),
                title => format!("About their house {}, named \"{title}\".", lot.lot_guid),
            };
            let outcome = book.take(from, lot.owner_guid, owner, Kind::NotSaid, words, now);
            osfr_tools::chat::system(&outcome.line(&name))
        }
        Request::Named(name) => {
            let online = || world.active_sessions.keys().copied().find(|guid| here(*guid).is_some_and(|here| here.person.name.eq_ignore_ascii_case(&name)));
            let guid = book.speaker(from.person.character, &name, now).or_else(online);
            let outcome = guid.map_or(Outcome::Unknown, |guid| {
                book.take(from, guid, here(guid), Kind::NotSaid, String::new(), now)
            });
            osfr_tools::chat::system(&outcome.line(&name))
        }
    });
    let reply = reply.map(|bytes| Delivery { recipient: session.id, bytes: wrap_application(&bytes) });
    Some(reply.into_iter().collect())
}
