//! A way out for who cannot walk on: a notch between steep rocks, or something under the land. One button
//! puts the player back where they stood a short while ago. The server is not asked: it takes the step as
//! walking. "I am stuck" on the map leads farther, but only once in five minutes.
use crate::{
    actor::{Player, Wish},
    feature::{Feature, Game},
    ground::{self, Ground},
    input::Mode,
    ui::{Edge, ROW, Ui},
};
use freerealms_net::Event;
use glam::{Vec2, Vec3, Vec3Swizzles};
use std::time::{Duration, Instant};

/// (R) Metres in which somebody who is stuck still moves about, and seconds of pushing the stick there
/// before the app looks whether any way leads out.
const ROOM: f32 = 1.5;
const PUSHED_S: f32 = 3.0;
/// (R) After a look that found a way the next one waits twice as long, at most so long, until they leave.
const WAIT_S: f32 = 30.0;
/// (R) After so many looks that found a way, some 21 seconds of pushing, the player has not found it: near
/// Farnum's farm it may be one direction of sixteen.
const UNSEEN: i32 = 3;
/// (R) It tries all directions, on foot and by jumps, for so long, and so far is out.
const WAYS: u32 = 16;
const LOOK_S: f32 = 3.0;
const OUT: f32 = 3.0;
/// (R) Falling faster than this is no way out.
const FALLS: f32 = 30.0;
/// (R) The time that a look may take in one frame. A step costs 0.02 ms on a Mac, a look some thousands.
const SHARE: Duration = Duration::from_micros(300);
/// (R) Places are kept so far apart, and one counts as left freely when the player is so far from it.
const APART: f32 = 2.0;
const LEFT: f32 = 4.0;
const MOST: usize = 24;
/// How far back, sideways and in height. The server's `movement.rs` takes 20 m and 35 m from one report to
/// the next, however soon it comes.
const REACH: [f32; 2] = [15.0, 25.0];
/// The middle of the body over the feet. What it passes has been passed by the player.
const CHEST: Vec3 = Vec3::new(0.0, 0.9, 0.0);

/// One way out, tried by a copy of the player's body on nobody's screen, some steps in each frame.
struct Try {
    body: Player,
    from: Vec3,
    wish: Wish,
    /// Where it stood last, and the seconds it still has.
    stood: Option<Vec3>,
    left: f32,
}

impl Try {
    /// The body goes on with the jump or the fall it is in: a new one in the air would find ways that
    /// nobody has.
    fn new(player: &Player, wish: Wish) -> Self {
        let stood = player.standing().then_some(player.feet);
        Self { body: player.clone(), from: player.feet, wish, stood, left: LOOK_S }
    }

    /// One step, and whether it led out once that is known.
    fn step(&mut self, grounds: &[&Ground], dt: f32) -> Option<bool> {
        self.body.step(self.wish, grounds, dt);
        self.left -= dt;
        let feet = self.body.feet;
        let out = feet.xz().distance(self.from.xz()) > OUT && self.body.fall_speed() < FALLS;
        if self.body.standing() {
            // Back where it stood before, it would do the same again.
            if out || self.stood.replace(feet).is_some_and(|stood| stood.distance(feet) < 1e-3) {
                return Some(out);
            }
        }
        (self.left <= 0.0).then_some(out)
    }
}

/// Where the player went, and whether they still get on.
#[derive(Default)]
pub struct Trail {
    /// Where they stood, the newest last, and whether they went away from there on their own feet.
    spots: Vec<(Vec3, bool)>,
    last: Option<Vec3>,
    /// How long they have pushed without leaving this place, and how many ways out were looked for in vain.
    anchor: Vec3,
    pushed: f32,
    tried: u32,
    /// The way that is being tried, the direction of the first one, and how many looks found a way here.
    now: Option<Try>,
    first: Vec2,
    found: i32,
    /// They came through the ground, and there is still something over them.
    sunk: bool,
}

impl Trail {
    /// One frame: where the player is now and where they want to go.
    pub fn follow(&mut self, player: &Player, push: Vec2, grounds: &[&Ground], dt: f32) {
        let feet = player.feet;
        let last = self.last.replace(feet).unwrap_or(feet);
        if last.xz().distance(feet.xz()) > REACH[0] {
            // Nobody walks like that: they were put here.
            *self = Self { last: Some(feet), anchor: feet, ..Self::default() };
        }
        let all = || grounds.iter().copied();
        if last != feet
            && let Some(down) = ground::passed(all(), last + CHEST, feet + CHEST)
        {
            self.sunk = down;
        }
        self.sunk &= ground::under_land(all(), feet + CHEST);

        let floor = || ground::floor(all(), feet, 0.1).is_some_and(|y| feet.y - y < 0.1);
        if player.standing() && !self.sunk && floor() {
            for (spot, left) in &mut self.spots {
                *left |= spot.xz().distance(feet.xz()) > LEFT;
            }
            if self.spots.last().is_none_or(|(spot, _)| spot.distance(feet) > APART) {
                self.spots.push((feet, false));
                if self.spots.len() > MOST {
                    self.spots.remove(0);
                }
            }
        }

        // The height of a jump is not leaving.
        if self.anchor.xz().distance(feet.xz()) > ROOM || (self.anchor.y - feet.y).abs() > OUT {
            (self.anchor, self.pushed, self.tried, self.now, self.found) = (feet, 0.0, 0, None, 0);
        }
        if push != Vec2::ZERO {
            self.pushed += dt;
        } else if !self.stuck() {
            // Short pushes long after each other do not add up, but the thumb may lift for a moment.
            self.pushed = (self.pushed - dt * 0.5).max(0.0);
            if self.pushed == 0.0 {
                (self.tried, self.now, self.found) = (0, None, 0);
            }
        }
        if self.pushed > (PUSHED_S * 2f32.powi(self.found)).min(WAIT_S) && !self.stuck() {
            self.look(player, push, grounds, dt.clamp(1.0 / 60.0, 1.0 / 40.0));
        }
    }

    /// Look for a way out, as far as one frame has time for it.
    fn look(&mut self, player: &Player, push: Vec2, grounds: &[&Ground], dt: f32) {
        let begun = Instant::now();
        while !self.stuck() {
            if self.now.is_none() {
                if self.tried == 0 {
                    // Mostly the way they came is free.
                    self.first = -push.normalize_or(Vec2::X);
                }
                let turn = Vec2::from_angle(self.tried as f32 * std::f32::consts::TAU / WAYS as f32);
                let wish = Wish { walk: turn.rotate(self.first), jump: self.tried >= WAYS, act: false };
                self.now = Some(Try::new(player, wish));
            }
            match self.now.as_mut().and_then(|now| now.step(grounds, dt)) {
                Some(true) => {
                    (self.pushed, self.tried, self.now) = (0.0, 0, None);
                    self.found += 1;
                    return;
                }
                Some(false) => (self.tried, self.now) = (self.tried + 1, None),
                None => {}
            }
            if begun.elapsed() > SHARE {
                return;
            }
        }
    }

    /// No way leads out, neither on foot nor by jumps.
    fn stuck(&self) -> bool {
        self.tried >= 2 * WAYS
    }

    /// Where the button would lead; `None` when nobody needs it. A way out that the app knows but the player
    /// does not find is none.
    pub fn offer(&self) -> Option<Vec3> {
        let feet = self.last?;
        let near = |spot: &Vec3| spot.xz().distance(feet.xz()) < REACH[0] && (spot.y - feet.y).abs() < REACH[1];
        let left = || self.spots.iter().rev().filter(|(_, left)| *left).map(|(spot, _)| *spot).find(near);
        if self.stuck() || self.sunk || self.found >= UNSEEN { left() } else { None }
    }

    /// Take it. The next time it leads farther back.
    pub fn take(&mut self) -> Option<Vec3> {
        let to = self.offer()?;
        self.spots.truncate(self.spots.iter().position(|(spot, _)| *spot == to)?);
        *self = Self { spots: std::mem::take(&mut self.spots), last: Some(to), anchor: to, ..Self::default() };
        Some(to)
    }
}

#[derive(Default)]
pub struct WayBack(Trail);

/// Who fights, plays or drives would win something by it, between two rounds and against the clock too.
fn free(game: &Game) -> bool {
    game.desk.modes.now().1 == Mode::Walk && !game.desk.goals
}

impl Feature for WayBack {
    fn name(&self) -> &'static str {
        "way_back"
    }

    fn event(&mut self, _: &mut Game, event: &Event) {
        if matches!(event, Event::SelfMoved { .. } | Event::Zone(_)) {
            self.reset();
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        let Some(world) = game.world.filter(|_| free(game)) else { return self.reset() };
        let grounds: Vec<_> = world.regions().map(|region| &region.ground).collect();
        let wish = game.input.walk();
        let push = Vec2::from_angle(game.desk.follow.yaw).rotate(Vec2::new(wish.y, wish.x));
        self.0.follow(game.player, push, &grounds, game.dt.min(0.25));
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        if !free(game) || self.0.offer().is_none() {
            return;
        }
        let place = ui.slot(Edge::Bottom, Vec2::new(190.0, ROW));
        if ui.button(place, "Step back out") && let Some(to) = self.0.take() {
            log::info!("the player steps back from {} to {to}", game.player.feet);
            let yaw = game.player.yaw;
            game.player.put(to, yaw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 30.0;

    fn go(player: &mut Player, trail: &mut Trail, land: &Ground, seconds: f32, walk: Vec2, jump: bool) {
        for _ in 0..(seconds / DT) as u32 {
            player.step(Wish { walk, jump, act: false }, &[land], DT);
            trail.follow(player, walk, &[land], DT);
        }
    }

    #[test]
    fn who_is_stuck_or_under_the_land_is_led_back_and_nobody_else() {
        // A meadow with a wall at its end, a pit in it, and a deep floor under it all.
        let v = Vec3::new;
        let mut land = Ground::over(Vec2::splat(-40.0), Vec2::splat(40.0));
        let mut level = |x: [f32; 2], z: [f32; 2], y: f32| {
            land.add([v(x[0], y, z[0]), v(x[1], y, z[0]), v(x[0], y, z[1])]);
            land.add([v(x[1], y, z[1]), v(x[1], y, z[0]), v(x[0], y, z[1])]);
        };
        level([-40.0, 20.0], [-40.0, 9.0], 0.0);
        level([-40.0, 20.0], [11.0, 40.0], 0.0);
        level([-40.0, -1.0], [9.0, 11.0], 0.0);
        level([1.0, 20.0], [9.0, 11.0], 0.0);
        level([-1.0, 1.0], [9.0, 11.0], -3.0);
        level([-40.0, 20.0], [-40.0, 40.0], -9.0);
        let corners = [v(-1.0, 0.0, 9.0), v(1.0, 0.0, 9.0), v(1.0, 0.0, 11.0), v(-1.0, 0.0, 11.0)];
        for at in 0..4 {
            let (a, b) = (corners[at], corners[(at + 1) % 4]);
            land.add([a, b, a - Vec3::Y * 3.0]);
            land.add([b, b - Vec3::Y * 3.0, a - Vec3::Y * 3.0]);
        }
        land.is_land();
        land.add([v(20.0, -9.0, -40.0), v(20.0, -9.0, 40.0), v(20.0, 20.0, 0.0)]);
        let start = || (Player::new(Vec3::ZERO, 0.0), Trail::default());

        // To the wall, leaning on it for a while, and away again.
        let (mut player, mut trail) = start();
        go(&mut player, &mut trail, &land, 12.0, Vec2::X, false);
        assert!(player.feet.x > 19.0 && trail.offer().is_none(), "{}", player.feet);
        go(&mut player, &mut trail, &land, 1.0, -Vec2::X, false);
        assert!(trail.offer().is_none());

        // Who pushes on and on does not see the way that the app knows, until they leave the place.
        go(&mut player, &mut trail, &land, 26.0, Vec2::X, false);
        assert!(trail.offer().is_some());
        go(&mut player, &mut trail, &land, 1.0, -Vec2::X, false);
        assert!(trail.offer().is_none());

        // Into the pit: nothing at once, then back to the meadow, and nothing there.
        let (mut player, mut trail) = start();
        go(&mut player, &mut trail, &land, 4.0, Vec2::Y * 0.4, false);
        assert_eq!((player.feet.y, trail.offer()), (-3.0, None));
        go(&mut player, &mut trail, &land, 5.0, Vec2::Y, false);
        let to = trail.offer().unwrap();
        assert!(to.y == 0.0 && (LEFT..REACH[0]).contains(&to.xz().distance(player.feet.xz())), "{to} from {}", player.feet);
        assert_eq!((trail.take(), trail.offer()), (Some(to), None));

        // The same for who jumps in there all the time: no jump counts as leaving, and none leads out.
        let (mut player, mut trail) = start();
        go(&mut player, &mut trail, &land, 4.0, Vec2::Y * 0.4, false);
        for _ in 0..8 {
            go(&mut player, &mut trail, &land, 0.7, Vec2::Y, true);
            go(&mut player, &mut trail, &land, 0.04, Vec2::ZERO, true);
        }
        assert!(player.feet.y < -1.0 && trail.offer().is_some(), "{}", player.feet);

        // Under the land, however well they walk there.
        let (mut player, mut trail) = start();
        go(&mut player, &mut trail, &land, 1.5, Vec2::X, false);
        player.put(player.feet - Vec3::Y * 3.0, 0.0);
        go(&mut player, &mut trail, &land, 2.0, Vec2::X, false);
        assert_eq!((player.feet.y, trail.offer().map(|to| to.y)), (-9.0, Some(0.0)));
    }
}
