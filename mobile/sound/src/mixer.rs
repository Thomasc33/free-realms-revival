//! Adds up what plays, on the device's audio thread: no locks, no files, no memory taken or freed.
use rtrb::{Consumer, Producer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed}},
};

/// Frames mixed in one go.
const BLOCK: usize = 256;
/// Nothing leaves louder than this.
const CEILING: f32 = 0.95;
/// Seconds a change of volume takes, so that it does not click.
const GLIDE: f32 = 0.008;
/// Seconds the limiter takes to let go.
const RELEASE: f32 = 0.15;

/// A number the audio thread reads while others change it.
#[derive(Default)]
pub(crate) struct Level(AtomicU32);

impl Level {
    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Relaxed);
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}

/// What the three threads know about one voice.
#[derive(Default)]
pub(crate) struct Control {
    pub left: Level,
    pub right: Level,
    pub speed: Level,
    /// Fade out quickly and end.
    pub stop: AtomicBool,
    /// Frames per second of its file.
    pub file_rate: AtomicU32,
    /// The first of it is there.
    pub ready: AtomicBool,
    /// The feeder has given everything there is.
    pub fed: AtomicBool,
    /// None of its files could be read.
    pub failed: AtomicBool,
    pub finished: AtomicBool,
}

pub(crate) struct Voice {
    pub frames: Consumer<[f32; 2]>,
    pub control: Arc<Control>,
    /// The four frames around the place that is heard, and how far it is between the middle two.
    around: [[f32; 2]; 4],
    phase: f32,
    gain: [f32; 2],
    started: bool,
}

impl Voice {
    pub fn new(frames: Consumer<[f32; 2]>, control: Arc<Control>) -> Self {
        Self { frames, control, around: [[0.0; 2]; 4], phase: 0.0, gain: [0.0; 2], started: false }
    }

    /// Add this voice to `out`; false when it is over. `late` counts frames that were not there in time.
    fn add(&mut self, out: &mut [[f32; 2]], rate: f32, glide: f32, late: &mut u64) -> bool {
        let control = &self.control;
        let stop = control.stop.load(Relaxed);
        if !self.started {
            if stop || control.failed.load(Relaxed) {
                return false;
            }
            if !control.ready.load(Acquire) {
                return true;
            }
            // The first sound of a voice is its hardest: it does not glide in.
            self.gain = [control.left.get(), control.right.get()];
            self.started = true;
        }
        let goal = if stop { [0.0; 2] } else { [control.left.get(), control.right.get()] };
        let step = (control.file_rate.load(Relaxed) as f32 * control.speed.get() / rate).clamp(0.0, 32.0);
        for out in out {
            self.phase += step;
            while self.phase >= 1.0 {
                let next = match self.frames.pop() {
                    Ok(frame) => frame,
                    Err(_) if control.fed.load(Acquire) && self.frames.is_empty() => {
                        // Two empty frames bring the last ones to their end.
                        if self.around[1..] == [[0.0; 2]; 3] {
                            return false;
                        }
                        [0.0; 2]
                    }
                    Err(_) => {
                        self.phase = self.phase.fract();
                        *late += 1;
                        break;
                    }
                };
                self.around = [self.around[1], self.around[2], self.around[3], next];
                self.phase -= 1.0;
            }
            for side in 0..2 {
                self.gain[side] += (goal[side] - self.gain[side]) * glide;
                let [a, b, c, d] = self.around.map(|frame| frame[side]);
                out[side] += self.gain[side] * between(a, b, c, d, self.phase);
            }
        }
        !(stop && self.gain[0].max(self.gain[1]) < 1e-3)
    }
}

/// The curve through four samples (Catmull-Rom), `t` of the way from `b` to `c`.
fn between(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let (p, q) = (3.0 * (b - c) + d - a, 2.0 * a - 5.0 * b + 4.0 * c - d);
    b + 0.5 * t * (c - a + t * (q + t * p))
}

/// Counted by the audio thread, for tests and the log.
#[derive(Default)]
pub struct Stats {
    /// Calls of the device.
    pub(crate) calls: AtomicU64,
    late: AtomicU64,
    pub(crate) voices: AtomicU32,
    /// The volume of everything.
    pub(crate) master: Level,
    /// Nothing is to be heard for now, whatever that volume says.
    pub(crate) hushed: AtomicBool,
}

impl Stats {
    /// Frames that were missing because decoding came too late. Each is a small gap.
    pub fn late(&self) -> u64 {
        self.late.load(Relaxed)
    }

    pub fn voices(&self) -> u32 {
        self.voices.load(Relaxed)
    }
}

pub struct Mixer {
    voices: Vec<Voice>,
    arriving: Consumer<Voice>,
    /// Finished voices go back to be freed where that may take time.
    leaving: Producer<Voice>,
    stats: Arc<Stats>,
    rate: f32,
    master: f32,
    /// What the limiter has turned everything down to.
    held: f32,
}

impl Mixer {
    pub(crate) fn new(arriving: Consumer<Voice>, leaving: Producer<Voice>, stats: Arc<Stats>, most: usize) -> Self {
        let voices = Vec::with_capacity(most);
        Self { voices, arriving, leaving, stats, rate: 48_000.0, master: 0.0, held: 1.0 }
    }

    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate.clamp(4_000, 768_000) as f32;
    }

    /// Fill `out`, frames of `channels` samples each.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        self.stats.calls.fetch_add(1, Relaxed);
        let glide = 1.0 - (-1.0 / (GLIDE * self.rate)).exp();
        let release = 1.0 / (RELEASE * self.rate);
        let mut late = 0;
        for out in out.chunks_mut(BLOCK * channels.max(1)) {
            while self.voices.len() < self.voices.capacity() {
                let Ok(voice) = self.arriving.pop() else { break };
                self.voices.push(voice);
            }
            let mut sum = [[0.0; 2]; BLOCK];
            let sum = &mut sum[..out.len() / channels.max(1)];
            let mut i = 0;
            while i < self.voices.len() {
                let over = self.voices[i].control.finished.load(Relaxed)
                    || !self.voices[i].add(sum, self.rate, glide, &mut late);
                if over && !self.leaving.is_full() {
                    let voice = self.voices.swap_remove(i);
                    voice.control.finished.store(true, Relaxed);
                    let _ = self.leaving.push(voice);
                } else {
                    if over {
                        self.voices[i].control.finished.store(true, Relaxed);
                    }
                    i += 1;
                }
            }
            let master = if self.stats.hushed.load(Relaxed) { 0.0 } else { self.stats.master.get() };
            for (frame, out) in sum.iter().zip(out.chunks_mut(channels.max(1))) {
                self.master += (master - self.master) * glide;
                let [left, right] = frame.map(|s| s * self.master);
                let peak = left.abs().max(right.abs());
                self.held = (self.held + (1.0 - self.held) * release).min(CEILING / peak.max(CEILING));
                match out {
                    [one] => *one = (left + right) * 0.5 * self.held,
                    [l, r, rest @ ..] => {
                        (*l, *r) = (left * self.held, right * self.held);
                        rest.fill(0.0);
                    }
                    [] => {}
                }
            }
        }
        self.stats.late.fetch_add(late, Relaxed);
        self.stats.voices.store(self.voices.len() as u32, Relaxed);
    }
}
