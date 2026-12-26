//! Timed challenges in the open world: the clock, the way to the next place, and the things to take
//! or use. The start, the goals, Quit and the result are the common windows of `movie`.
use crate::{
    feature::{Feature, Game},
    features::finger,
    fonts::Face,
    hud::{GOLD, WHITE},
    input::Key,
    stage::{On, Shape},
    ui::{Edge, Ui},
};
use freerealms_net::{
    Event,
    wire::{
        Op,
        challenge::{self, Pin},
        minigame::{self, News},
        server::world_challenge::TYPE_ID,
        talk,
    },
};
use glam::{Vec2, Vec3};
use std::{collections::BTreeSet, f32::consts::PI};

const RED: [f32; 4] = [1.0, 0.45, 0.4, 1.0];
/// `click_range` of `world_challenges.json`, a little less: the server knows a place a moment old.
const REACH: f32 = 5.5;
/// (R) From here on the clock is red.
const HURRY_S: f32 = 10.0;
const NEXT: &str = "next";
/// `open challenge.auto` lets a test walk to the next place by itself, with the keys of the player.
const AUTO: &str = "auto";

#[derive(Default)]
pub struct Challenge {
    /// The run that was offered or goes on, and whether it goes on.
    run: Option<(i32, bool)>,
    left: Option<f32>,
    next: Option<Pin>,
    /// The course's actors that stand about.
    things: BTreeSet<u64>,
    auto: bool,
    walk: Walk,
}

/// The walk of a test.
#[derive(Default)]
struct Walk {
    goal: Vec3,
    way: Vec<Vec3>,
    /// Until the next look and the next TAKE, and where the last look was.
    left: f32,
    take: f32,
    from: Vec3,
}

impl Challenge {
    /// A test's walk: search the way, go it with the keys of the player and take what is in reach.
    fn walk_alone(&mut self, game: &mut Game, goal: Vec3) {
        /// So often it looks whether it came on.
        const LOOK_S: f32 = 0.7;
        const TAKE_S: f32 = 0.25;
        const THERE: f32 = 0.9;
        let feet = game.player.feet;
        let reach = self.at_hand(game).is_some();
        let walk = &mut self.walk;
        walk.left -= game.dt;
        let look = walk.left <= 0.0;
        let stuck = look && feet.distance(walk.from) < 1.0;
        if stuck || walk.goal != goal {
            (walk.goal, walk.way) = (goal, finger::way(game, goal));
        }
        if look {
            (walk.left, walk.from) = (LOOK_S, feet);
            game.input.key(Key::Jump, stuck);
            game.input.key(Key::Jump, false);
        }
        walk.take -= game.dt;
        if reach && walk.take <= 0.0 {
            walk.take = TAKE_S;
            game.input.key(Key::Act, true);
            game.input.key(Key::Act, false);
        }
        let gone = walk.way.iter().rposition(|at| (*at - feet).with_y(0.0).length() < THERE);
        walk.way.drain(..gone.map_or(0, |last| last + 1));
        let to = walk.way.first().copied().unwrap_or(goal) - feet;
        game.desk.follow.yaw = to.z.atan2(to.x);
        game.input.key(Key::Forward, true);
    }

    fn on(&self) -> bool {
        self.run.is_some_and(|(_, on)| on)
    }

    fn end(&mut self, game: &mut Game) {
        for guid in std::mem::take(&mut self.things) {
            game.unmark(guid.to_string());
        }
        game.unmark(NEXT);
        if self.auto {
            game.input.key(Key::Forward, false);
        }
        *self = Self { auto: self.auto, ..Self::default() };
    }

    /// The nearest thing that can be taken or used from here.
    fn at_hand(&self, game: &Game) -> Option<u64> {
        let near = self.things.iter().filter_map(|guid| Some((game.distance(*guid)?, *guid)));
        near.filter(|(away, _)| *away < REACH).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, guid)| guid)
    }
}

impl Feature for Challenge {
    fn name(&self) -> &'static str {
        "challenge"
    }

    fn wants(&self) -> &'static [Op] {
        &[minigame::RUNS, challenge::CLOCK, challenge::CLOCK_STOPPED, challenge::PIN]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        match minigame::news(packet) {
            Some(News::Offer(offer)) => {
                self.end(game);
                self.run = (offer.kind == TYPE_ID).then_some((offer.key, false));
            }
            Some(News::Started(key)) if self.run == Some((key, false)) => self.run = Some((key, true)),
            Some(News::Over { key, .. } | News::Removed(key)) if self.run.is_some_and(|run| run.0 == key) => self.end(game),
            _ if !self.on() => {}
            _ if challenge::CLOCK_STOPPED.matches(packet) => self.left = None,
            _ => {
                if let Some(seconds) = challenge::clock(packet) {
                    self.left = Some(seconds as f32);
                } else if let Some(pin) = challenge::pin(packet) {
                    self.next = pin;
                    match pin {
                        Some(pin) => game.mark(NEXT, On::Place(pin.at.into()), Shape::Beam(7.0, [1.0, 0.8, 0.2, 0.5])),
                        None => game.unmark(NEXT),
                    }
                }
            }
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            // The things come between the Go and the server's word that it has begun.
            Event::Added(actor) if self.run.is_some() && challenge::is_thing(actor.guid) => {
                self.things.insert(actor.guid);
                game.mark(actor.guid.to_string(), On::Actor(actor.guid), Shape::Ring(0.9, GOLD));
            }
            Event::Removed { guid } if self.things.remove(guid) => game.unmark(guid.to_string()),
            // The marks are gone with the place. The server ends the run by itself.
            Event::Zone(_) => (self.things, self.next) = Default::default(),
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if let Some(left) = &mut self.left {
            *left = (*left - game.dt).max(0.0);
        }
        if let Some(pin) = self.next.filter(|_| self.auto && self.on()) {
            self.walk_alone(game, pin.at.into());
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, _: &mut Ui) {
        self.auto |= screen == AUTO && game.desk.testing;
        game.close(screen);
    }

    fn tap(&mut self, game: &mut Game, _: Vec2, actor: Option<u64>) -> bool {
        let Some(guid) = actor.filter(|guid| self.on() && self.things.contains(guid)) else { return false };
        if game.distance(guid).is_some_and(|away| away < REACH) {
            game.send(&talk::interact(guid));
        } else {
            game.say("Get closer first.");
        }
        true
    }

    fn action(&self, game: &Game) -> Option<String> {
        self.at_hand(game).filter(|_| self.on()).map(|_| "TAKE".into())
    }

    fn act(&mut self, game: &mut Game) -> bool {
        let Some(guid) = self.at_hand(game).filter(|_| self.on()) else { return false };
        game.send(&talk::interact(guid));
        true
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(left) = self.left.filter(|_| self.on()) else { return };
        let mut place = ui.slot(Edge::Top, Vec2::new(150.0, if self.next.is_some() { 46.0 } else { 30.0 }));
        ui.hud.rounded(place, 8.0, [0.04, 0.08, 0.15, 0.6]);
        let seconds = left.ceil() as u32;
        let color = if left < HURRY_S { RED } else { WHITE };
        ui.line(place.top(30.0), Face::Bold, 22.0, color, &format!("{}:{:02}", seconds / 60, seconds % 60), 0.5);
        if let Some(pin) = self.next {
            let way = Vec3::from(pin.at) - game.player.feet;
            let words = format!("{:.0} m {}", way.length(), side(way, game.desk.follow.yaw));
            ui.line(place.top(14.0), Face::Body, 12.0, GOLD, &words, 0.5);
        }
    }
}

/// For a test's thumb: the direction nearest to the goal in which nothing is in the way for `lookout` metres.
pub(super) fn way_round(game: &Game, from: Vec3, goal: Vec3, lookout: f32) -> f32 {
    let way = goal - from;
    let (straight, reach) = (way.z.atan2(way.x), lookout.min(way.length()));
    let open = |yaw: &f32| game.free(from, Vec3::new(yaw.cos(), 0.0, yaw.sin()), reach) >= reach;
    let ways = [0.0, 0.6, -0.6, 1.2, -1.2, 1.8, -1.8].map(|off| straight + off);
    ways.into_iter().find(open).unwrap_or(straight)
}

/// Where that is, for somebody who looks along `yaw`.
pub(super) fn side(way: Vec3, yaw: f32) -> &'static str {
    let turn = crate::actor::turn_between(yaw, way.z.atan2(way.x));
    match turn.abs() {
        off if off < PI / 6.0 => "ahead",
        off if off > PI * 5.0 / 6.0 => "behind you",
        _ if turn > 0.0 => "to the right",
        _ => "to the left",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_is_told_as_the_camera_sees_it() {
        // Yaw 0 looks along +x, and turning right goes to +z.
        for (way, told) in [(Vec3::X, "ahead"), (Vec3::Z, "to the right"), (-Vec3::Z, "to the left"), (-Vec3::X, "behind you")] {
            assert_eq!(side(way, 0.0), told);
        }
        assert_eq!(side(Vec3::Z, PI * 2.5), "ahead");
    }
}
