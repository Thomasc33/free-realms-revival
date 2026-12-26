//! Stop and save requests from the program that runs this server on a thread.
use super::card_line::{self, CardLine};
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

type Job = Box<dyn FnOnce(Result<(), String>) + Send>;

/// The server's end, for [`run`].
pub struct Control {
    stop: Arc<AtomicBool>,
    saved: Arc<AtomicBool>,
    players: Arc<Mutex<Vec<u64>>>,
    refused: Arc<Mutex<Vec<u64>>>,
    jobs: Receiver<Job>,
    cards: Receiver<CardLine>,
    pub(super) leases: Option<Vec<fs::File>>,
    /// Open the card game's port when the content asks for it.
    pub(super) card_port: bool,
}

/// The caller's end. Dropping it does not stop the server.
#[derive(Clone)]
pub struct Handle {
    stop: Arc<AtomicBool>,
    saved: Arc<AtomicBool>,
    players: Arc<Mutex<Vec<u64>>>,
    refused: Arc<Mutex<Vec<u64>>>,
    jobs: SyncSender<Job>,
    cards: SyncSender<CardLine>,
}

pub fn control() -> (Handle, Control) {
    let (stop, saved) = <(Arc<AtomicBool>, Arc<AtomicBool>)>::default();
    let (players, refused) = <(Arc<Mutex<Vec<u64>>>, Arc<Mutex<Vec<u64>>>)>::default();
    let (sender, jobs) = sync_channel(4);
    let (line, cards) = sync_channel(4);
    let handle = Handle {
        stop: stop.clone(),
        saved: saved.clone(),
        players: players.clone(),
        refused: refused.clone(),
        jobs: sender,
        cards: line,
    };
    (handle, Control { stop, saved, players, refused, jobs, cards, leases: None, card_port: true })
}

impl Handle {
    /// Save every player and return from [`run`], within a step or so.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Whether [`run`] ended with every player on disk, also when it ended with an error.
    pub fn saved(&self) -> bool {
        self.saved.load(Ordering::Relaxed)
    }

    /// Whether this character is in the world. A session can end without a word to its client, such as
    /// when a save fails.
    pub fn plays(&self, character: u64) -> bool {
        self.players.lock().unwrap_or_else(PoisonError::into_inner).contains(&character)
    }

    /// Whether this character's save could not be loaded when it last logged in. Its client hears nothing of that,
    /// and a server that is only slow says no.
    pub fn refused(&self, character: u64) -> bool {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner).contains(&character)
    }

    /// A new line to the card service: this server opens no port for it. It speaks as the PC's card
    /// window does (`osfr_tools::card_service`) and ends at once if the content has no card game.
    pub fn card_line(&self) -> Result<CardLine, String> {
        let (app, server) = card_line::line();
        self.cards.try_send(server).map_err(|_| "the server has stopped or is busy")?;
        Ok(app)
    }

    /// Write everything that is not on disk yet, then run `then` with the outcome while the world
    /// stands still, so files it copies belong together. An error means the server is gone or busy
    /// for longer than `wait`; `then` may still run after that one.
    pub fn save_then<T: Send + 'static>(
        &self,
        wait: Duration,
        then: impl FnOnce(Result<(), String>) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (done, result) = sync_channel(1);
        let job: Job = Box::new(move |saved| {
            let _ = done.send(then(saved));
        });
        self.jobs.try_send(job).map_err(|_| "the server has stopped or is busy saving")?;
        result.recv_timeout(wait).map_err(|_| "the server did not answer the save".into())
    }
}

impl Control {
    /// Serve a save the caller holds already (`osfr_tools::save_lease`), so nobody gets in between.
    pub fn holding(mut self, leases: Vec<fs::File>) -> Self {
        self.leases = Some(leases);
        self
    }

    /// No port for the card game: this program has a line of its own to it ([`Handle::card_line`]).
    pub fn without_card_port(mut self) -> Self {
        self.card_port = false;
        self
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub(super) fn saved(&self) {
        self.saved.store(true, Ordering::Relaxed);
    }

    pub(super) fn serve(&self, server: &mut Server) {
        while let Ok(job) = self.jobs.try_recv() {
            job(server.save_all().map_err(|error| error.to_string()));
        }
        while let Ok(line) = self.cards.try_recv() {
            server.join_card(line);
        }
        tell(&self.players, server.world.active_sessions.keys().copied());
        tell(&self.refused, server.world.unloadable.iter().copied());
    }
}

fn tell(list: &Mutex<Vec<u64>>, now: impl Iterator<Item = u64>) {
    let mut list = list.lock().unwrap_or_else(PoisonError::into_inner);
    list.clear();
    list.extend(now);
}

/// The program goes on without this server, and may start another: a phone has no room for two
/// terrains.
impl Drop for Control {
    fn drop(&mut self) {
        tell(&self.players, std::iter::empty());
        osfr_tools::world::forget_floor();
    }
}

impl Server {
    /// What `shutdown` writes, with everyone still playing. Only poses wait to be written
    /// (`POSITION_SAVE_MS`); every other change was saved when it happened.
    fn save_all(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let now_ms = self.start.elapsed().as_millis() as u64;
        let mut failed = 0;
        for session in self.sessions.values_mut() {
            // The same sessions `end_session` saves.
            let another_owns = self
                .world
                .active_sessions
                .get(&session.character_guid)
                .is_some_and(|owner| *owner != session.id);
            if !session.selected_character
                || another_owns
                || self.world.trade_recovery.contains_key(&session.character_guid)
            {
                continue;
            }
            match contain(|| Ok(save(&session.state_path, &session.gateway.snapshot())?)) {
                Ok(()) => {
                    session.position_dirty = false;
                    session.position_saved_ms = Some(now_ms);
                }
                Err(_) => failed += 1,
            }
        }
        self.world.pending_placements.retain(|path, pose| retry_placement(path, pose).is_err());
        self.flush_security();
        failed += self.world.pending_placements.len() + self.world.lost_placements;
        if failed != 0 {
            return Err(format!("{failed} characters could not be saved").into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_asked_of_a_server_that_ended_is_an_error_at_once() {
        let (handle, control) = control();
        handle.stop();
        assert!(control.stopped() && !handle.saved());
        control.saved();
        drop(control);
        assert!(handle.saved());
        assert!(handle.save_then(Duration::from_secs(60), |saved| saved).is_err());
        assert!(handle.card_line().is_err());
    }
}
