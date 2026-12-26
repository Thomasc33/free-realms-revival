//! Keeps every playing voice supplied with decoded sound, half a second ahead.
use crate::{
    decode::Decoder,
    mixer::Control,
    random::{Deck, Random},
    tables::{Order, Rounds, SoundFile},
};
use fr_assets::{Error, Packs};
use rtrb::Producer;
use std::{
    collections::HashSet,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::Ordering::{Relaxed, Release},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::Duration,
};

// [`Feeder::pump`] catches what a damaged file does to a decoder.
#[cfg(not(panic = "unwind"))]
compile_error!("the sound needs a build that unwinds: Symphonia panics on some damaged WAV files");

/// Frames decoded ahead for each voice.
pub(crate) const AHEAD: usize = 24_000;
/// Frames given to one voice before the next has its turn.
const TURN: usize = 4_096;

/// A file that gives less than this part of a second is as good as empty.
const LEAST: u32 = 100;

/// What one voice plays.
pub(crate) struct Program {
    pub files: Vec<SoundFile>,
    pub order: Order,
    pub rounds: Rounds,
    pub pause: f32,
    pub pause_spread: f32,
}

pub(crate) struct Job {
    pub program: Program,
    pub frames: Producer<[f32; 2]>,
    pub control: Arc<Control>,
    state: State,
}

#[derive(Default)]
struct State {
    deck: Deck,
    open: Option<Decoder>,
    /// Decoded, and not yet taken from the front.
    waiting: Vec<[f32; 2]>,
    taken: usize,
    silence: usize,
    /// Files begun, and those of them in a row that gave next to nothing.
    begun: u32,
    empty: usize,
    /// Frames the last one gave, with the pause before it.
    given: usize,
    heard: bool,
    /// The next file has another rate and starts when the ring has run dry.
    drain: Option<Decoder>,
}

/// The packs, and which files of them were found missing or damaged: each is told once.
struct Files {
    packs: Arc<Packs>,
    told: HashSet<String>,
}

impl Files {
    fn open(&mut self, name: &str) -> Option<Decoder> {
        let failed = |error: &Error| {
            if self.told.insert(name.into()) {
                match error {
                    Error::Missing(_) => log::info!("sound: {name} is not on this device"),
                    error => log::warn!("sound: {name}: {error:?}"),
                }
            }
        };
        Decoder::open(&self.packs, name).inspect_err(failed).ok()
    }
}

impl Job {
    pub fn new(program: Program, frames: Producer<[f32; 2]>, control: Arc<Control>) -> Self {
        Self { program, frames, control, state: State::default() }
    }

    /// Give up to a turn of frames. False when there is nothing more to give.
    fn feed(&mut self, files: &mut Files, random: &mut Random, gave: &mut bool) -> bool {
        let Self { program, frames, control, state } = self;
        if frames.is_abandoned() || control.stop.load(Relaxed) {
            return false;
        }
        let mut room = frames.slots().min(TURN);
        while room > 0 {
            if let Some(next) = state.drain.take() {
                if frames.slots() < frames.buffer().capacity() {
                    state.drain = Some(next);
                    return true;
                }
                control.file_rate.store(next.rate, Relaxed);
                state.open = Some(next);
            }
            if state.silence > 0 {
                let n = state.silence.min(room);
                push(frames, std::iter::repeat_n([0.0; 2], n));
                (state.silence, room, *gave) = (state.silence - n, room - n, true);
                continue;
            }
            if state.taken < state.waiting.len() {
                let n = room.min(state.waiting.len() - state.taken);
                push(frames, state.waiting[state.taken..][..n].iter().copied());
                (state.taken, room, *gave) = (state.taken + n, room - n, true);
                state.heard = true;
                continue;
            }
            if let Some(open) = &mut state.open {
                match open.next() {
                    Some(piece) => {
                        state.waiting.clear();
                        state.waiting.extend_from_slice(piece);
                        (state.taken, state.given) = (0, state.given + piece.len());
                        if state.given >= (open.rate / LEAST) as usize {
                            state.empty = 0;
                        }
                    }
                    None => state.open = None,
                }
                continue;
            }
            let more = match program.rounds {
                Rounds::One(n) => state.begun < n,
                Rounds::List => (state.begun as usize) < program.files.len(),
                Rounds::Loop | Rounds::Endless => true,
            };
            if !more {
                return false;
            }
            // Without one good file it would go round for ever, and keep the others waiting.
            if state.empty > program.files.len() {
                state.heard = false;
                return false;
            }
            let Some(file) = state.deck.draw(&program.files, program.order, random) else { return false };
            let file = &program.files[file];
            state.empty += 1;
            if let Some(decoder) = files.open(&file.name) {
                let rate = decoder.rate as f32;
                let mut wait = file.delay;
                if state.begun > 0 {
                    wait += program.pause + random.unit() * program.pause_spread;
                }
                state.silence = (wait * rate) as usize;
                state.given = state.silence;
                let known = control.file_rate.load(Relaxed);
                if known == 0 || known == decoder.rate {
                    control.file_rate.store(decoder.rate, Relaxed);
                    state.open = Some(decoder);
                } else {
                    state.drain = Some(decoder);
                }
            }
            state.begun = state.begun.saturating_add(1);
        }
        true
    }
}

fn push(frames: &mut Producer<[f32; 2]>, more: impl ExactSizeIterator<Item = [f32; 2]>) {
    if let Ok(room) = frames.write_chunk_uninit(more.len()) {
        room.fill_from_iter(more);
    }
}

/// Runs on a thread of its own, or is pumped by hand where the output is not a device.
pub struct Feeder {
    files: Files,
    arriving: Receiver<Job>,
    jobs: Vec<Job>,
    random: Random,
}

impl Feeder {
    pub(crate) fn new(packs: Arc<Packs>, arriving: Receiver<Job>, random: Random) -> Self {
        let files = Files { packs, told: HashSet::new() };
        Self { files, arriving, jobs: Vec::new(), random }
    }

    /// Fill every voice up.
    pub fn pump(&mut self) {
        loop {
            self.jobs.extend(self.arriving.try_iter());
            let mut gave = false;
            let (files, random) = (&mut self.files, &mut self.random);
            self.jobs.retain_mut(|job| {
                // The decoders are other people's work on files that may be damaged: whatever goes wrong
                // in them costs that one sound.
                let feed = AssertUnwindSafe(|| job.feed(files, random, &mut gave));
                let more = catch_unwind(feed).unwrap_or(false);
                let control = &job.control;
                if job.frames.slots() < AHEAD {
                    control.ready.store(true, Release);
                }
                if !more {
                    control.failed.store(!job.state.heard, Relaxed);
                    control.fed.store(true, Release);
                }
                more
            });
            if !gave {
                return;
            }
        }
    }

    /// Until the [`crate::Sounds`] it belongs to is gone.
    pub(crate) fn run(mut self) {
        loop {
            let next = if self.jobs.is_empty() {
                self.arriving.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                self.arriving.recv_timeout(Duration::from_millis(50))
            };
            match next {
                Ok(job) => self.jobs.push(job),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.pump();
        }
    }
}
