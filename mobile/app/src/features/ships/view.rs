//! The battle on the screen: the camera, the ships and the sea, and the captain's instruments.
use super::{
    BOARD, CAVE,
    battle::{Battle, SPLASH_S},
};
use crate::{
    feature::Game,
    features::challenge::side,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    input::{Disc, Key},
    library::Look,
    stage::{On, Shape, Shot},
    ui::{Edge, FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    text,
    wire::ships::{self, flag, state},
};
use glam::{Mat4, Quat, Vec2, Vec3};

const BACK: [f32; 4] = [0.04, 0.08, 0.15, 0.6];
const HOLD: [f32; 4] = [0.85, 0.6, 0.15, 0.95];
const HULL: [f32; 4] = [0.25, 0.7, 0.3, 0.95];
const LOW: [f32; 4] = [0.8, 0.25, 0.2, 0.95];
/// (R) How long a broken ship takes to go under.
const SINKS_S: f32 = 4.0;
/// `countdown_seconds` of `ship_combat.json`.
const COUNTDOWN_S: f32 = 5.0;

impl Battle {
    /// The camera, farther away than on land; the thumb turns it all the same.
    pub(super) fn look(&self, game: &mut Game) {
        /// (R) At the usual distance of 6.5 m on land this shows some 50 m of sea around the ship.
        const FARTHER: f32 = 8.0;
        let follow = game.desk.follow;
        let (sin, cos) = follow.yaw.sin_cos();
        // Never under the water.
        let (up, flat) = (follow.pitch + 0.1).clamp(0.1, 1.4).sin_cos();
        let forward = Vec3::new(cos * flat, -up, sin * flat);
        let target = game.player.feet + Vec3::Y * 6.0;
        let away = game.free(target, -forward, follow.distance * FARTHER).max(18.0);
        game.shoot(Shot { eye: target - forward * away, target, fov_y: 1.0, alone: None });
    }

    /// Put everything where it is now.
    pub(super) fn show(&mut self, game: &mut Game) {
        let me = game.me();
        let mut shown: Vec<(String, On, Shape)> = Vec::new();
        let nowhere = On::Place(Vec3::ZERO);
        for (guid, ship) in &self.ships {
            let (at, heading) = ship.shown;
            let under = (ship.sinking / SINKS_S).min(1.0);
            // (R) The swell.
            let swell = game.time * 1.1 + ship.ship.slot as f32;
            let turn = Quat::from_rotation_y(heading)
                * Quat::from_rotation_z(swell.sin() * 0.025 + under * 0.5)
                * Quat::from_rotation_x((swell * 0.7).sin() * 0.015);
            let place = Mat4::from_rotation_translation(turn, at - Vec3::Y * under * 14.0);
            // The masts look as the worst state says that the hull has come to.
            let states = ship.ship.damage.iter().filter(|state| ship.health <= state.health);
            let mast = states.min_by_key(|state| state.health).map(|state| &state.mast);
            for (i, actor) in ship.ship.actors.iter().enumerate() {
                let names = mast.into_iter().chain([&ship.ship.flag]);
                let textures = names.filter(|name| !name.is_empty()).cloned().collect();
                let look = Look { actor: actor.clone(), textures, tint: ship.ship.colour.clone(), color: None };
                shown.push((format!("ship {guid} {i}"), nowhere, Shape::Body { look, place }));
            }
            if *guid != me {
                let captain = self.captains.get(guid);
                let (name, color) = captain.map_or(("", WHITE), |captain| (captain.name.as_str(), captain.color));
                let share = 100.0 * ship.health.max(0) as f32 / ship.ship.health.max(1) as f32;
                let chests = match ship.hold {
                    0 => String::new(),
                    1 => ", 1 chest".into(),
                    many => format!(", {many} chests"),
                };
                let words = format!("{name} {share:.0}%{chests}");
                shown.push((format!("name {guid}"), On::Place(at + Vec3::Y * 20.0), Shape::Text(words, color)));
            }
        }
        for (id, pickup) in &self.pickups {
            if let Some(actor) = self.models.get(&pickup.model) {
                let place = Mat4::from_rotation_translation(Quat::from_rotation_y(game.time * 0.5), pickup.at);
                let textures = vec![pickup.texture.clone()];
                let look = Look { actor: actor.clone(), textures, ..Look::default() };
                shown.push((format!("pickup {id}"), nowhere, Shape::Body { look, place }));
            }
            shown.push((format!("light {id}"), On::Place(pickup.at), Shape::Beam(16.0, [1.0, 0.85, 0.3, 0.35])));
        }
        let model = |id: i32| Some(Shape::Model { file: self.models.get(&id)?.clone(), yaw: 0.0, scale: 1.0 });
        for (id, ball) in &self.balls {
            shown.extend(model(ball.model).map(|shape| (format!("ball {id}"), On::Place(ball.at), shape)));
        }
        for (slot, dock) in self.arena.docks.iter().enumerate() {
            shown.extend(model(dock.chest).map(|shape| (format!("dock {slot}"), On::Place(dock.bank.into()), shape)));
        }
        let home = self.home(me);
        if let Some(home) = home {
            shown.push(("home".into(), On::Place(home + Vec3::Y * 12.0), Shape::Text("Your dock".into(), GOLD)));
        }
        // What was up and is not any more goes.
        let names: Vec<String> = shown.iter().map(|(name, ..)| name.clone()).collect();
        for gone in self.marks.iter().filter(|name| !names.contains(name)) {
            game.unmark(gone.as_str());
        }
        self.marks = names;
        for (name, on, shape) in shown {
            game.mark(name, on, shape);
        }

        let water = self.arena.water + 0.3;
        let (time, eye) = (game.time, game.view.eye);
        let level = |at: Vec3| Vec3::new(at.x, water, at.z);
        let paint = game.paint();
        if let (Some(home), Some(dock)) = (home, self.arena.docks.first()) {
            paint.ring(level(home), dock.bank_radius, 0.8, [1.0, 0.85, 0.3, 0.7]);
        }
        for pool in &self.arena.pools {
            for i in 0..4 {
                let share = (i as f32 / 4.0 - time * 0.3).rem_euclid(1.0);
                paint.ring(level(pool.at.into()), pool.radius * share, 0.9, [0.8, 0.95, 1.0, 0.7 * share]);
            }
        }
        for splash in &self.splashes {
            let share = splash.age / SPLASH_S;
            paint.ring(splash.at, 0.5 + share * 3.5, 0.6, [1.0, 1.0, 1.0, 1.0 - share]);
        }
        for ball in self.balls.values() {
            paint.line(eye, ball.at, ball.at - ball.velocity * 0.12, 0.35, [1.0, 0.9, 0.7, 0.5]);
        }
    }

    pub(super) fn hud(&self, game: &mut Game, ui: &mut Ui) {
        self.clock(game, ui);
        let me = game.me();
        let standings = self.standings();
        let mut list = ui.slot(Edge::Right, Vec2::new(190.0, standings.len().min(6) as f32 * 17.0 + 8.0));
        ui.hud.rounded(list, 8.0, BACK);
        list = list.shrink(4.0);
        for (guid, captain) in standings.into_iter().take(6) {
            let mut row = list.top(17.0);
            let face = if guid == me { Face::Bold } else { Face::Body };
            ui.line(row.right(52.0), Face::Bold, 12.0, GOLD, &captain.gold.to_string(), 1.0);
            ui.line(row, face, 12.0, captain.color, &captain.name, 0.0);
        }
        let Some(ship) = self.ships.get(&me) else { return };
        let mut bars = ui.slot(Edge::Bottom, Vec2::new(220.0, 40.0));
        let (health, full) = (ship.health.max(0), ship.ship.health.max(1));
        let share = health as f32 / full as f32;
        ui.bar(bars.top(18.0), share, if share < 0.35 { LOW } else { HULL }, &format!("Hull {health} / {full}"));
        bars.top(4.0);
        let room = ship.ship.hold.max(1);
        ui.bar(bars, ship.hold as f32 / room as f32, HOLD, &format!("Chests {} / {room}", ship.hold));
        if self.state == state::PLAYING {
            self.guns(game, ui, ship.ship.guns);
        }
    }

    /// The time, the gold, and what to do next.
    fn clock(&self, game: &Game, ui: &mut Ui) {
        let me = game.me();
        let mut top = ui.slot(Edge::Top, Vec2::new(230.0, 46.0));
        ui.hud.rounded(top, 8.0, BACK);
        let mut line = top.top(28.0).shrink(2.0);
        if self.state == state::PLAYING {
            let left = (self.arena.lasts - self.since).max(0.0).ceil() as u32;
            ui.line(line.left(70.0), Face::Bold, 20.0, WHITE, &format!("{}:{:02}", left / 60, left % 60), 0.5);
            let gold = self.captains.get(&me).map_or(0, |captain| captain.gold);
            ui.line(line, Face::Bold, 16.0, GOLD, &format!("{gold} gold"), 0.5);
        } else {
            let words = match self.state {
                state::COUNTDOWN => format!("Starts in {:.0}", (COUNTDOWN_S - self.since).ceil().max(1.0)),
                state::GAME_OVER | state::EXITING => "The battle is over".into(),
                _ => "Waiting for the others".into(),
            };
            ui.line(line, Face::Bold, 16.0, WHITE, &words, 0.5);
        }
        let Some(ship) = self.ships.get(&me) else { return };
        let words = if ship.flags & flag::SINKING != 0 {
            "You are sunk! A new ship waits at your dock.".into()
        } else if let Some(goal) = self.goal(me) {
            let way = goal - ship.at;
            let what = if ship.hold > 0 { "Your dock" } else { "Treasure" };
            format!("{what}: {:.0} m {}", way.length(), side(way, game.desk.follow.yaw))
        } else {
            "All the gold is taken. Sink a rich captain!".into()
        };
        ui.line(top.shrink(1.0), Face::Body, 12.0, WHITE, &words, 0.5);
    }

    /// A button for each broadside, with a gold ring when it would hit.
    fn guns(&self, game: &mut Game, ui: &mut Ui, all: u32) {
        let target = self.target(game.me());
        let right = ui.screen.jump();
        let left = Disc { center: right.center - Vec2::new(right.radius * 2.0 + 14.0, 0.0), ..right };
        let sides = [(ships::LEFT, left, "Left", self.guns.0, 1), (ships::RIGHT, right, "Right", self.guns.1, 2)];
        for (side, disc, label, loaded, key) in sides {
            if target == Some(side) {
                ui.hud.disc(Disc { radius: disc.radius + 5.0, ..disc }, GOLD, 4.0);
            }
            let pressed = ui.round(disc, None, label, 1.0 - loaded as f32 / all.max(1) as f32);
            let held = ui.held(Rect::around(disc.center, Vec2::splat(disc.radius * 2.0)));
            if (pressed || held || game.pressed.contains(&Key::Number(key))) && loaded > 0 && !self.held {
                game.send(&ships::fire(side));
            }
        }
    }

    pub(super) fn board(&self, game: &mut Game, ui: &mut Ui) {
        let me = game.me();
        let mut body = ui.window("The battle is over", Vec2::new(560.0, 360.0));
        let foot = body.bottom(ROW);
        body.bottom(GAP);
        let cells = |ui: &mut Ui, mut row: Rect, color: [f32; 4], [name, gold, kills, score]: [&str; 4]| {
            for value in [score, kills, gold] {
                ui.line(row.right(80.0), Face::Bold, 14.0, color, value, 1.0);
            }
            ui.line(row, Face::Bold, 14.0, color, name, 0.0);
        };
        cells(ui, body.top(24.0).shrink(3.0), FAINT, ["Captain", "Gold", "Sunk", "Score"]);
        for (i, (guid, captain)) in self.standings().into_iter().enumerate() {
            let row = body.top(26.0);
            if guid == me {
                ui.hud.rounded(row, 6.0, [1.0, 1.0, 1.0, 0.12]);
            }
            let [gold, kills, score] = [captain.gold, captain.kills, captain.score].map(|number| number.to_string());
            let name = format!("{}. {}", i + 1, captain.name);
            cells(ui, row.shrink(3.0), if guid == me { GOLD } else { WHITE }, [&name, &gold, &kills, &score]);
        }
        if ui.button(foot, "Go on") {
            game.close(BOARD);
        }
    }

    /// The choice of a ship and a flag; the sea goes on around it.
    pub(super) fn cave(&mut self, game: &mut Game, ui: &mut Ui) {
        let safe = ui.safe();
        let frame = Rect::around(safe.center(), Vec2::new(620.0, 360.0).min(safe.size()));
        ui.panel(frame);
        ui.cover(frame);
        let mut body = frame.shrink(12.0);
        let mut head = body.top(ROW);
        if ui.button(head.right(100.0), "Keep mine") {
            game.close(CAVE);
        }
        ui.line(head, Face::Title, 20.0, GOLD, "Choose a flag, then a ship", 0.0);
        body.top(GAP);
        let (models, flags) = &self.choice;
        let mut left = body.left(body.size().x * 0.62);
        left.right(GAP);
        let (mut taken, mut flown) = (None, None);
        ui.list("ships.fleet", left, models.len(), 56.0, |ui, i, row| {
            let model = &models[i];
            let word = |id: i32| text(id).unwrap_or_default();
            let name = format!("{} ({}, {} guns)", word(model.name), word(model.size), model.guns);
            if ui.item(row, Some(&Icon::Image(model.icon)), &name, &format!("{} chests", model.hold)) {
                taken = Some(model.key.clone());
            }
        });
        ui.grid("ships.flags", body, flags.len(), Vec2::splat(52.0), |ui, i, cell| {
            let chosen = flags[i].key == self.flag;
            if ui.tile(cell.shrink(2.0), Some(&Icon::Set(flags[i].icon)), 0, chosen, &format!("Flag {}", i + 1)) {
                flown = Some(flags[i].key.clone());
            }
        });
        if let Some(flag) = flown {
            self.flag = flag;
        }
        if let Some(key) = taken {
            game.send(&ships::choose(&key, &self.flag));
            game.close(CAVE);
        }
    }
}
