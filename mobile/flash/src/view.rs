//! Which part of a movie fills the picture. The movies were made for a mouse and 1024x768; on a
//! phone a player has to zoom in to hit a 40 unit tile.

/// (R) Close enough for any button of the original movies on the smallest phone.
const MOST_ZOOM: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    movie: (f64, f64),
    picture: (f64, f64),
    /// The point of the movie in the middle of the picture.
    middle: (f64, f64),
    /// Pixels to a movie unit.
    scale: f64,
}

impl View {
    /// All of the movie, as large as fits.
    pub fn whole(movie: (u32, u32), picture: (u32, u32)) -> Self {
        let size = |(w, h): (u32, u32)| (f64::from(w.max(1)), f64::from(h.max(1)));
        let (movie, picture) = (size(movie), size(picture));
        let scale = (picture.0 / movie.0).min(picture.1 / movie.1);
        Self { movie, picture, middle: (movie.0 / 2.0, movie.1 / 2.0), scale }
    }

    pub(crate) fn scale(&self) -> f64 {
        self.scale
    }

    fn smallest(&self) -> f64 {
        (self.picture.0 / self.movie.0).min(self.picture.1 / self.movie.1)
    }

    /// The rectangle (x, y, width, height) of the movie, as large as fits.
    pub fn part(&mut self, (x, y, w, h): (f64, f64, f64, f64)) {
        let scale = (self.picture.0 / w.max(1.0)).min(self.picture.1 / h.max(1.0));
        self.look(scale, (x + w / 2.0, y + h / 2.0));
    }

    /// Two fingers moved: what was under them stays under them.
    pub fn pinch(&mut self, from: [(f64, f64); 2], to: [(f64, f64); 2]) {
        let middle = |[a, b]: [(f64, f64); 2]| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let apart = |[a, b]: [(f64, f64); 2]| (a.0 - b.0).hypot(a.1 - b.1).max(1.0);
        let held = self.to_movie(middle(from));
        let scale = self.limit(self.scale * apart(to) / apart(from));
        let to = middle(to);
        let middle =
            (held.0 - (to.0 - self.picture.0 / 2.0) / scale, held.1 - (to.1 - self.picture.1 / 2.0) / scale);
        self.look(scale, middle);
    }

    fn limit(&self, scale: f64) -> f64 {
        let smallest = self.smallest();
        if scale.is_finite() { scale.clamp(smallest, smallest * MOST_ZOOM) } else { smallest }
    }

    /// Never past the movie's edges; a side that fits entirely stays centred.
    fn look(&mut self, scale: f64, middle: (f64, f64)) {
        self.scale = self.limit(scale);
        let along = |at: f64, movie: f64, picture: f64| {
            let half = picture / self.scale / 2.0;
            if half * 2.0 >= movie || !at.is_finite() { movie / 2.0 } else { at.clamp(half, movie - half) }
        };
        self.middle =
            (along(middle.0, self.movie.0, self.picture.0), along(middle.1, self.movie.1, self.picture.1));
    }

    /// The length of a movie unit in the picture.
    pub fn unit(&self) -> f64 {
        self.scale
    }

    /// Where a point of the picture is in the movie.
    pub fn to_movie(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.middle.0 + (x - self.picture.0 / 2.0) / self.scale,
            self.middle.1 + (y - self.picture.1 / 2.0) / self.scale,
        )
    }

    /// Where a point of the movie is in the picture.
    pub fn to_picture(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.picture.0 / 2.0 + (x - self.middle.0) * self.scale,
            self.picture.1 / 2.0 + (y - self.middle.1) * self.scale,
        )
    }

    /// The scale in percent and the place of the movie's root that show this view, for a player
    /// that itself fits the whole movie into the picture.
    pub(crate) fn root(&self) -> (f64, f64, f64) {
        let whole = self.smallest();
        let corner = self.to_picture((0.0, 0.0));
        let edge = |picture: f64, movie: f64| (picture - movie * whole) / 2.0;
        (
            self.scale / whole * 100.0,
            (corner.0 - edge(self.picture.0, self.movie.0)) / whole,
            (corner.1 - edge(self.picture.1, self.movie.1)) / whole,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn zooming_keeps_the_fingers_on_the_board_and_the_movie_on_the_screen() {
        // Mining's movie on a phone held sideways.
        let whole = View::whole((650, 768), (2796, 1290));
        assert_eq!(whole.root(), (100.0, 0.0, 0.0));

        let mut view = whole;
        view.part((125.0, 170.0, 420.0, 420.0));
        // The movie's whole width fits, so only its height follows the board.
        assert!(near(view.to_picture((325.0, 380.0)), (1398.0, 645.0)), "the board is in the middle");
        assert!(near(view.to_movie(view.to_picture((10.0, 700.0))), (10.0, 700.0)));

        let mut view = whole;
        let from = [(1300.0, 600.0), (1500.0, 700.0)];
        let under = view.to_movie((1400.0, 650.0));
        view.pinch(from, [(1200.0, 550.0), (1600.0, 750.0)]);
        assert!((view.to_movie((1400.0, 650.0)).1 - under.1).abs() < 1e-6, "fingers keep their place");

        view.pinch(from, [(9000.0, 9000.0), (9000.0, 9000.0)]);
        assert_eq!(view, whole, "no smaller than the whole, and centred again");
        view.pinch([(0.0, 0.0); 2], [(f64::NAN, 0.0), (1.0, 1.0)]);
        assert!(view.scale.is_finite() && view.middle.0.is_finite());
    }
}
