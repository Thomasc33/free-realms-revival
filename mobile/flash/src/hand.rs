//! How a finger plays the part of the mouse. Most movies are content with [`Movie::touch`]. The arcade
//! games look at the pointer once per frame, each in its own manner, so here the finger waits for
//! the movie: between two of its steps the movie runs exactly one frame.
use crate::movie::{Bridge, Movie, Touch};
use ruffle_core::{PlayerEvent, events::MouseButton};
use std::collections::VecDeque;

/// (R) After a pause the movie does not catch up more than this.
const MOST_BEHIND_S: f64 = 0.25;
/// (R) A finger this many steps ahead of the movie is not followed further, only its lifting is.
const MOST_STEPS: usize = 256;
const OUTSIDE: Step = Step::Jump(-1000.0, -1000.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// The finger only points while it is down. Lifting it clicks there: small things need a look.
    Point,
    /// The button is down with the finger, and the pointer goes at most this far in one frame, in
    /// the movie's units: a grid of tiles takes only the neighbour of the last one.
    Pull(f64),
    /// The button is down one frame after the pointer is there: the sword must turn first.
    Swing,
    /// The pointer without a button, which would keep a "roll over" from happening.
    Hover,
}

/// The movies that need this, with their frames per second.
fn way(movie: &str) -> Option<(Way, f64)> {
    Some(match movie.to_ascii_lowercase().rsplit_once('.')?.0 {
        "forceperception" => (Way::Point, 30.0),
        "towerdefense" => (Way::Point, 35.0),
        "game_mailsorting" | "game_artifact" => (Way::Pull(20.0), 30.0),
        "game_sword" => (Way::Swing, 30.0),
        "game_music" => (Way::Hover, 30.0),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    To(f64, f64),
    /// There at once, however far: a new finger, not one that moved.
    Jump(f64, f64),
    Press,
    Lift,
    /// Nothing more in this frame.
    Rest,
}

pub struct Hand {
    way: Option<(Way, f64)>,
    steps: VecDeque<Step>,
    at: (f64, f64),
    pressed: bool,
    /// Seconds the movie is behind.
    behind: f64,
}

impl Hand {
    /// The hand for a movie, by its file's name.
    pub fn new(movie: &str) -> Self {
        Self { way: way(movie), steps: VecDeque::new(), at: (0.0, 0.0), pressed: false, behind: 0.0 }
    }

    /// A finger at (x, y) in pixels of the drawn size.
    pub fn touch(&mut self, movie: &mut Movie, touch: Touch, x: f64, y: f64) {
        match self.way {
            Some((way, _)) => self.plan(way, touch, x, y),
            None => {
                movie.touch(touch, x, y);
            }
        }
    }

    fn plan(&mut self, way: Way, touch: Touch, x: f64, y: f64) {
        use Step::{Jump, Lift, Press, Rest, To};
        match (way, touch) {
            (_, Touch::Move) if self.steps.len() >= MOST_STEPS => {}
            (_, Touch::Move) | (Way::Hover, _) => self.steps.push_back(To(x, y)),
            (Way::Point, Touch::Down) => self.steps.push_back(Jump(x, y)),
            (Way::Point, Touch::Up) => self.steps.extend([To(x, y), Rest, Press, Rest, Lift, Rest]),
            (Way::Pull(_) | Way::Swing, Touch::Down) => self.steps.extend([Jump(x, y), Rest, Press, Rest]),
            (Way::Pull(_) | Way::Swing, Touch::Up) => self.steps.extend([To(x, y), Rest, Lift, Rest]),
        }
    }

    /// Press a button of the movie's, at (x, y) in the movie's own units.
    pub fn press(&mut self, movie: &mut Movie, at: (f64, f64)) {
        use Step::{Jump, Lift, Press, Rest};
        let (x, y) = movie.view().to_picture(at);
        if self.way.is_some() {
            self.steps.extend([Jump(x, y), Rest, Press, Rest, Lift, Rest]);
        } else {
            movie.touch(Touch::Down, x, y);
            movie.touch(Touch::Up, x, y);
        }
    }

    /// Whether the movie has seen all that the finger did.
    pub fn is_idle(&self) -> bool {
        self.steps.is_empty()
    }

    /// The finger meant something else: forget what it began.
    pub fn cancel(&mut self, movie: &mut Movie) {
        self.steps.clear();
        if self.way.is_none() {
            let Step::Jump(x, y) = OUTSIDE else { return };
            movie.touch(Touch::Move, x, y);
            movie.touch(Touch::Up, x, y);
        } else if self.pressed {
            self.steps.extend([OUTSIDE, Step::Lift, Step::Rest]);
        }
    }

    /// Let `seconds` pass for the movie and the finger on it.
    pub fn advance(&mut self, movie: &mut Movie, seconds: f64, bridge: &mut dyn Bridge) {
        let Some((_, rate)) = self.way else { return movie.advance(seconds, bridge) };
        self.behind = (self.behind + seconds.max(0.0)).min(MOST_BEHIND_S);
        while self.behind * rate >= 1.0 {
            self.behind -= 1.0 / rate;
            let unit = movie.view().unit();
            for step in self.next_frame(unit) {
                self.apply(movie, step);
            }
            // A hair more than a frame, or rounding would now and then make it none.
            movie.advance(1.000_01 / rate, bridge);
        }
    }

    /// What happens before the movie's next frame. `unit` is the movie's, in pixels.
    fn next_frame(&mut self, unit: f64) -> Vec<Step> {
        let mut now = Vec::new();
        while let Some(step) = self.steps.pop_front() {
            match step {
                Step::Rest => break,
                Step::Press | Step::Lift => {}
                Step::Jump(x, y) => self.at = (x, y),
                Step::To(x, y) => {
                    let (from_x, from_y) = self.at;
                    let away = (x - from_x).hypot(y - from_y);
                    if let Some((Way::Pull(most), _)) = self.way
                        && away > most * unit
                    {
                        let share = most * unit / away;
                        self.at = (from_x + (x - from_x) * share, from_y + (y - from_y) * share);
                        now.push(Step::To(self.at.0, self.at.1));
                        self.steps.push_front(step);
                        break;
                    }
                    self.at = (x, y);
                }
            }
            now.push(step);
        }
        now
    }

    fn apply(&mut self, movie: &mut Movie, step: Step) {
        let ((x, y), button) = (self.at, MouseButton::Left);
        movie.event(match step {
            Step::To(x, y) | Step::Jump(x, y) => PlayerEvent::MouseMove { x, y },
            Step::Press => PlayerEvent::MouseDown { x, y, button, index: None },
            Step::Lift => PlayerEvent::MouseUp { x, y, button },
            Step::Rest => return,
        });
        match step {
            Step::Press => self.pressed = true,
            Step::Lift => self.pressed = false,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Step::{Jump, Lift, Press, To};

    fn frames(movie: &str, touches: &[(Touch, f64, f64)]) -> Vec<Vec<Step>> {
        let mut hand = Hand::new(movie);
        let (way, _) = hand.way.expect("a movie with a way of its own");
        touches.iter().for_each(|&(touch, x, y)| hand.plan(way, touch, x, y));
        let mut out = Vec::new();
        while !hand.steps.is_empty() {
            out.push(hand.next_frame(1.0));
        }
        out
    }

    #[test]
    fn a_finger_plays_the_mouse_each_movie_was_made_for() {
        let tap = [(Touch::Down, 5.0, 5.0), (Touch::Move, 9.0, 5.0), (Touch::Up, 9.0, 5.0)];
        let point = [vec![Jump(5.0, 5.0), To(9.0, 5.0), To(9.0, 5.0)], vec![Press], vec![Lift]];
        assert_eq!(frames("ForcePerception.gfx", &tap), point);
        // The sword turns to the finger before it strikes, and strikes before it moves on.
        let swing = [vec![Jump(5.0, 5.0)], vec![Press], vec![To(9.0, 5.0), To(9.0, 5.0)], vec![Lift]];
        assert_eq!(frames("game_sword.gfx", &tap), swing);
        assert!(frames("game_music.gfx", &tap).concat().iter().all(|step| matches!(step, To(..))));
        assert!(Hand::new("game_mining.gfx").way.is_none());
    }

    #[test]
    fn a_fast_finger_touches_every_tile_on_its_way() {
        let pull = [(Touch::Down, 100.0, 20.0), (Touch::Move, 200.0, 20.0), (Touch::Up, 200.0, 20.0)];
        let steps = frames("game_mailsorting.swf", &pull);
        assert_eq!(steps[..2], [vec![Jump(100.0, 20.0)], vec![Press]]);
        let place = |step: &Step| if let To(x, _) | Jump(x, _) = step { Some(*x) } else { None };
        let at: Vec<f64> = steps.iter().flatten().filter_map(place).collect();
        assert!(at.windows(2).all(|two| (0.0..=20.0).contains(&(two[1] - two[0]))), "{at:?}");
        assert_eq!((at.last(), steps.last()), (Some(&200.0), Some(&vec![Lift])));
    }
}
