//! Draws less where a device is too slow for all of it, and more again when it is not.

/// How much of the world is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    /// How strong the extras are: the farther lamps on objects and people, and the sun and the sky in the
    /// ground. At 0 they cost nothing.
    pub extras: f32,
    /// The world's picture as a share of the screen's width and height. The interface is always sharp.
    pub size: f32,
}

/// (R) From all to least.
const STEPS: [Detail; 4] = [
    Detail { extras: 1.0, size: 1.0 },
    Detail { extras: 0.0, size: 1.0 },
    Detail { extras: 0.0, size: 0.75 },
    Detail { extras: 0.0, size: 0.6 },
];

/// (R) The extras come and go in so many seconds: all at once, a wall near the player changes its colour.
const FADE_S: f32 = 1.0;
/// (R) Frames are judged over so many seconds, without the slowest tenth: those loaded something.
const JUDGED_S: f32 = 3.0;
/// (R) Above the first a step down is due, below the second a step up can be tried, in seconds a frame.
const SLOW_S: f32 = 1.0 / 40.0;
const GOOD_S: f32 = 1.0 / 50.0;
/// Longer than any frame that was only drawn: the app was away, or the world was loading.
const PAUSE_S: f32 = 0.25;
/// (R) The first step up comes after so long. Each that fails doubles it, up to the second.
const UP_S: f32 = 20.0;
const UP_MOST_S: f32 = 320.0;
/// (R) Where drawing less does not help, for instance where the system allows only 30 frames a second, all
/// is drawn again and nothing is tried for so long.
const REST_S: f32 = 300.0;

pub struct Pace {
    step: usize,
    /// How strong the extras are now, on their way to what the step says.
    extras: f32,
    frames: Vec<f32>,
    /// Seconds of good frames since the last change.
    good: f32,
    up: f32,
    /// The last change was a step up, not yet judged.
    risen: bool,
    /// The most seconds a frame on this way down.
    from: Option<f32>,
    rest: f32,
}

impl Default for Pace {
    fn default() -> Self {
        Self { step: 0, extras: STEPS[0].extras, frames: Vec::new(), good: 0.0, up: UP_S, risen: false, from: None, rest: 0.0 }
    }
}

impl Pace {
    pub fn detail(&self) -> Detail {
        Detail { extras: self.extras, ..STEPS[self.step] }
    }

    /// After a frame of the world. Whoever stops calling this begins anew with [`Pace::pause`].
    pub fn frame(&mut self, dt: f32) {
        let left = STEPS[self.step].extras - self.extras;
        self.extras += left.clamp(-dt / FADE_S, dt / FADE_S);
        if self.rest > 0.0 {
            self.rest -= dt;
            return;
        }
        // These frames are neither of the last step nor of this one.
        if left != 0.0 {
            return;
        }
        if dt > PAUSE_S {
            return self.pause();
        }
        self.frames.push(dt);
        let judged: f32 = self.frames.iter().sum();
        if judged < JUDGED_S {
            return;
        }
        self.frames.sort_by(f32::total_cmp);
        self.frames.truncate((self.frames.len() * 9).div_ceil(10));
        let mean = self.frames.iter().sum::<f32>() / self.frames.len() as f32;
        self.frames.clear();
        let step = self.judge(mean, judged);
        if step != self.step {
            let (was, ms) = (std::mem::replace(&mut self.step, step), mean * 1e3);
            let Detail { extras, size } = STEPS[step];
            log::info!("{ms:.1} ms a frame: drawing step {was} -> {step}, extras {extras}, size {size}");
        }
    }

    pub fn pause(&mut self) {
        self.frames.clear();
    }

    /// The next step.
    fn judge(&mut self, mean: f32, judged: f32) -> usize {
        let risen = std::mem::take(&mut self.risen);
        if mean <= SLOW_S {
            self.from = None;
            self.good = if mean < GOOD_S { self.good + judged } else { 0.0 };
            if self.step == 0 || self.good < self.up {
                return self.step;
            }
            (self.good, self.risen) = (0.0, true);
            return self.step - 1;
        }
        self.good = 0.0;
        if risen {
            self.up = (self.up * 2.0).min(UP_MOST_S);
        }
        // The first judged frames may be partly from before it got slow.
        let from = self.from.map_or(mean, |from| from.max(mean));
        self.from = Some(from);
        if self.step + 1 < STEPS.len() {
            return self.step + 1;
        }
        // Judged once, at the end of the way down: later the place is another one.
        let helped = mean < from * 0.9;
        self.from = Some(f32::INFINITY);
        if helped {
            return self.step;
        }
        (self.from, self.rest) = (None, REST_S);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds a frame takes, by step; play for so long, and say which steps there were.
    fn play(pace: &mut Pace, seconds: f32, frame: impl Fn(usize) -> f32) -> Vec<usize> {
        let (mut time, mut steps) = (0.0, vec![pace.step]);
        while time < seconds {
            let dt = frame(pace.step);
            time += dt;
            pace.frame(dt);
            if steps.last() != Some(&pace.step) {
                steps.push(pace.step);
            }
        }
        steps
    }

    #[test]
    fn a_slow_device_finds_its_step_and_seldom_tries_another() {
        let mut pace = Pace::default();
        assert_eq!(play(&mut pace, 60.0, |_| 1.0 / 60.0), [0]);
        // Fast enough only with the smaller picture. It tries more after 20, 40, 80, 160 and 320 s.
        let slow = |step| [0.040, 0.033, 0.017, 0.017][step];
        assert_eq!(play(&mut pace, 15.0, slow), [0, 1, 2]);
        assert_eq!(play(&mut pace, 600.0, slow), [2, 1, 2, 1, 2, 1, 2, 1, 2]);
        // It has cooled down.
        assert_eq!(play(&mut pace, 1000.0, |_| 1.0 / 60.0), [2, 1, 0]);
    }

    #[test]
    fn where_less_does_not_help_all_is_drawn() {
        let mut pace = Pace::default();
        assert_eq!(play(&mut pace, 200.0, |_| 1.0 / 30.0), [0, 1, 2, 3, 0]);
        // Helped, though not enough: it stays at the least.
        let mut pace = Pace::default();
        assert_eq!(play(&mut pace, 200.0, |step| 0.080 - 0.012 * step as f32), [0, 1, 2, 3]);
    }

    #[test]
    fn the_extras_fade_and_then_stay() {
        let mut pace = Pace::default();
        play(&mut pace, 3.2, |_| 0.030);
        let part = pace.detail().extras;
        assert!(pace.step == 1 && part > 0.5 && part < 1.0, "{part}");
        play(&mut pace, 1.0, |_| 0.030);
        assert_eq!((pace.step, pace.detail().extras), (1, 0.0));
        // Up again after 20 s, and all of it soon after.
        play(&mut pace, 30.0, |_| 0.016);
        assert_eq!((pace.step, pace.detail().extras), (0, 1.0));
    }

    #[test]
    fn loading_and_pauses_do_not_count() {
        let mut pace = Pace::default();
        for i in 0..2000 {
            pace.frame(if i % 100 == 0 { 2.0 } else if i % 20 == 0 { 0.2 } else { 1.0 / 60.0 });
        }
        assert_eq!(pace.step, 0);
    }
}
