//! How far the player sees when the system is short of memory: half as far at once, then slowly
//! farther again.

/// (R) So long it has to stay quiet before the view grows.
const QUIET_S: f32 = 180.0;
/// (R) How much farther the view goes each time.
const GROWTH: f32 = 1.5;
/// (R) The least share. The world has a least distance too.
const LEAST: f32 = 0.1;

pub struct Sight {
    /// The part of the place's own view that is shown.
    share: f32,
    /// Seconds since the last warning or growth, and how many it takes to grow.
    quiet: f32,
    wait: f32,
    /// The last change was a growth.
    grown: bool,
    /// The system is still short of memory. Android tells; an iPhone only warns.
    pub short: bool,
}

impl Default for Sight {
    fn default() -> Self {
        Self { share: 1.0, quiet: 0.0, wait: QUIET_S, grown: false, short: false }
    }
}

impl Sight {
    pub fn share(&self) -> f32 {
        self.share
    }

    /// The system warns. When the last growth brought that on, the next one takes twice as long, so
    /// that warning and growth do not follow each other for ever.
    pub fn warn(&mut self) {
        if self.grown && self.quiet < self.wait {
            self.wait *= 2.0;
        }
        (self.share, self.quiet, self.grown) = ((self.share * 0.5).max(LEAST), 0.0, false);
    }

    /// `dt` seconds of play went by.
    pub fn rest(&mut self, dt: f32) {
        self.quiet = if self.short { 0.0 } else { self.quiet + dt };
        if self.share < 1.0 && self.quiet >= self.wait {
            (self.share, self.quiet, self.grown) = ((self.share * GROWTH).min(1.0), 0.0, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_grows_back_and_warnings_after_a_growth_make_it_slower() {
        let mut sight = Sight::default();
        sight.warn();
        assert_eq!(sight.share(), 0.5);
        sight.rest(QUIET_S - 1.0);
        assert_eq!(sight.share(), 0.5);
        (0..10).for_each(|_| sight.rest(QUIET_S));
        assert_eq!(sight.share(), 1.0);
        // While the shortage lasts it only gets shorter, and then the quiet counts from its end.
        sight.warn();
        sight.short = true;
        (0..10).for_each(|_| sight.rest(QUIET_S));
        assert_eq!(sight.share(), 0.5);
        sight.short = false;
        sight.rest(QUIET_S - 1.0);
        assert_eq!(sight.share(), 0.5);
        sight.rest(1.0);
        assert_eq!(sight.share(), 0.75);
        // A phone that warns a minute after every growth: ever fewer of them.
        let mut growths = 0;
        for _ in 0..24 * 60 {
            let before = sight.share();
            sight.rest(60.0);
            growths += u32::from(sight.share() > before);
            if sight.grown && sight.quiet >= 60.0 || before == 1.0 {
                sight.warn();
            }
        }
        assert!((1..=9).contains(&growths), "{growths} in a day");
    }
}
