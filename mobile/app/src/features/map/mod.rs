//! The map: a small one on the main screen, the whole one with the places to travel to, and the line
//! on the ground that leads to the goal of the quest.
mod tiles;

use crate::{
    app::OPEN_WORLD,
    feature::{Entry, Feature, Game},
    features::games::ways,
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    icons::Icon,
    input::{Disc, Mode},
    stage::On,
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op,
        map::{self, Kind, Place},
    },
};
use glam::{Vec2, Vec3};
use tiles::{Look, Tiles};

const ATLAS: &str = "atlas";
const GOAL: Color = [1.0, 0.82, 0.25, 1.0];
/// (R) Metres a point stands for on the small map, and between the nearest and the widest look.
const SMALL: f32 = 1.1;
const NEAREST: f32 = 0.4;
const WIDEST: f32 = 6.0;
/// (R) How often the way is asked for, as the client does.
const PATH_S: f32 = 5.0;

#[derive(Default)]
pub struct Map {
    tiles: Tiles,
    zone: String,
    /// This is the open world: only that has places, and only there can one travel.
    open: bool,
    places: Vec<Place>,
    look: Option<Look>,
    chosen: Option<i32>,
    /// Where the finger was, while it moves the map.
    held: Option<Vec2>,
    /// The way to the goal: its places, and the goal it was asked for.
    path: Vec<Vec3>,
    goal: Option<Vec3>,
    wait: f32,
    /// "Get unstuck" was pressed once.
    unsure: bool,
}

/// Where the quest leads; the quests' own mark says it.
fn goal(game: &Game) -> Option<Vec3> {
    match game.desk.stage.marks.get(&("quests", "way".into()))?.on {
        On::Place(place) => Some(place),
        _ => None,
    }
}

/// The part of a way that the player is at.
fn nearest(path: &[Vec3], feet: Vec3) -> Option<usize> {
    let near = |place: &Vec3| place.distance(feet);
    path.iter().enumerate().min_by(|(_, a), (_, b)| near(a).total_cmp(&near(b))).map(|(i, _)| i)
}

/// Where a way leads from here: the place on it that is some steps ahead.
fn next(path: &[Vec3], feet: Vec3) -> Option<Vec3> {
    /// (R) Far enough to be a direction, and still before the next turn or two.
    const AHEAD: f32 = 12.0;
    let rest = &path[nearest(path, feet)?..];
    let mut gone = 0.0;
    let turn = rest.windows(2).find_map(|part| {
        let long = part[0].distance(part[1]);
        gone += long;
        (gone >= AHEAD).then(|| part[1].lerp(part[0], ((gone - AHEAD) / long.max(1e-3)).min(1.0)))
    });
    turn.or(rest.last().copied())
}

fn name(place: &Place) -> String {
    text(place.name).unwrap_or_else(|| "A place".into())
}

/// The picture of a place on the map. The server names one for battles alone; the warpstones' id is
/// that of the crossed swords too, so they have their own here.
fn icon(place: &Place) -> Icon {
    match place.kind {
        Kind::Warpstone => Icon::file("icon_item_warpstone_64.dds"),
        Kind::Unfound => Icon::file("icon_item_warpstone_disable_64.dds"),
        Kind::Battle | Kind::Other => Icon::Image(place.icon),
    }
}

/// An arrow head with its tip where the player looks.
fn arrow(ui: &mut Ui, at: Vec2, yaw: f32, thick: f32, color: Color) {
    const LONG: f32 = 9.0;
    const DOTS: u8 = 9;
    // Up is +x and right is +z, so the yaw turns to the right from the top.
    let way = Vec2::new(yaw.sin(), -yaw.cos());
    let tip = at + way * LONG;
    for side in [-0.65, 0.65] {
        let tail = at + (way.perp() * side - way * 0.7) * LONG;
        for i in 0..DOTS {
            let center = tip.lerp(tail, f32::from(i) / f32::from(DOTS - 1));
            ui.hud.disc(Disc { center, radius: thick }, color, 0.0);
        }
    }
}

fn dot(ui: &mut Ui, at: Vec2, radius: f32, color: Color) {
    ui.hud.disc(Disc { center: at, radius: radius + 1.5 }, [0.0, 0.0, 0.0, 0.7], 0.0);
    ui.hud.disc(Disc { center: at, radius }, color, 0.0);
}

impl Map {
    /// The player, the goal and the way to it, over a map drawn before.
    fn overlay(&self, game: &Game, ui: &mut Ui, rect: Rect, look: Look) {
        let outside = ui.hud.clip.replace(rect);
        for part in self.path.windows(2) {
            let (a, b) = (look.screen(rect, part[0]), look.screen(rect, part[1]));
            let steps = (a.distance(b) / 5.0).ceil().clamp(1.0, 60.0);
            for i in 0..steps as u32 {
                let at = a.lerp(b, i as f32 / steps);
                ui.hud.disc(Disc { center: at, radius: 1.5 }, GOAL, 0.0);
            }
        }
        if let Some(goal) = goal(game) {
            // A goal beyond the edge shows there.
            let inside = rect.shrink(9.0);
            let at = look.screen(rect, goal).clamp(inside.min, inside.max);
            dot(ui, at, 6.0, GOAL);
        }
        let me = look.screen(rect, game.player.feet);
        arrow(ui, me, game.player.yaw, 3.6, [0.0, 0.0, 0.0, 1.0]);
        arrow(ui, me, game.player.yaw, 2.2, WHITE);
        ui.hud.clip = outside;
    }

    /// Draw the way on the ground, the next forty metres of it.
    fn trail(&self, game: &mut Game) {
        const SHOWN: f32 = 40.0;
        const WIDE: f32 = 0.35;
        let (feet, eye) = (game.player.feet, game.view.eye);
        let Some(from) = nearest(&self.path, feet) else { return };
        let mut gone = 0.0;
        for part in self.path[from..].windows(2) {
            gone += part[0].distance(part[1]);
            if gone > SHOWN {
                break;
            }
            let up = Vec3::Y * 0.25;
            let color = [1.0, 0.82, 0.25, 0.55 * (1.0 - gone / SHOWN)];
            // Dashes, which show the way they lead.
            let end = part[0].lerp(part[1], 0.6);
            game.paint().line(eye, part[0] + up, end + up, WIDE, color);
        }
    }

    fn small(&self, game: &mut Game, ui: &mut Ui) {
        let side = if ui.compact() { 104.0 } else { 150.0 };
        let rect = ui.slot(Edge::TopRight, Vec2::splat(side));
        let look = Look { middle: Vec2::new(game.player.feet.x, game.player.feet.z), metres: SMALL };
        ui.hud.rounded(Rect { min: rect.min - 2.0, max: rect.max + 2.0 }, 6.0, [0.0, 0.0, 0.0, 0.55]);
        self.tiles.draw(ui, rect, look);
        let outside = ui.hud.clip.replace(rect);
        for place in &self.places {
            let at = look.screen(rect, Vec3::from(place.at));
            if rect.holds(at) {
                ui.icon(Rect::around(at, Vec2::splat(20.0)), &icon(place));
            }
        }
        ui.hud.clip = outside;
        self.overlay(game, ui, rect, look);
        if ui.tapped(rect) {
            game.open(ATLAS);
        }
    }

    fn atlas(&mut self, game: &mut Game, ui: &mut Ui) {
        let mut body = ui.window("Map", ui.screen.size);
        let feet = Vec2::new(game.player.feet.x, game.player.feet.z);
        if self.tiles.is_empty() {
            let foot = body.bottom(ROW);
            ui.line(body, Face::Body, TEXT, FAINT, "There is no map of this place.", 0.5);
            return self.unstuck(game, ui, Rect::around(foot.center(), Vec2::new(foot.size().x.min(260.0), ROW)));
        }
        let mut side = body.right(if ui.compact() { 220.0 } else { 260.0 });
        body.right(GAP);
        let (min, max) = self.tiles.bounds();
        let mut look = self.look.unwrap_or(Look { middle: feet, metres: 1.6 });

        // The finger moves the map; a tap chooses the nearest place.
        let mut tapped = None;
        let drag = ui.drag(body);
        if let Some(drag) = drag {
            if let Some(before) = self.held {
                let by = (drag.at - before) * look.metres;
                look.middle += Vec2::new(by.y, -by.x);
            }
            tapped = drag.tap.then_some(drag.at);
        }
        self.held = drag.filter(|drag| !drag.dropped).map(|drag| drag.at);
        look.middle = look.middle.clamp(min, max);

        self.tiles.draw(ui, body, look);
        let outside = ui.hud.clip.replace(body);
        let mut nearest: Option<(f32, i32)> = None;
        for place in &self.places {
            let at = look.screen(body, Vec3::from(place.at));
            if !Rect::around(body.center(), body.size() + 40.0).holds(at) {
                continue;
            }
            let large = if place.kind == Kind::Other && look.metres > 2.5 { 18.0 } else { 30.0 };
            if self.chosen == Some(place.id) {
                ui.hud.disc(Disc { center: at, radius: large * 0.65 }, GOLD, 3.0);
            }
            ui.icon(Rect::around(at, Vec2::splat(large)), &icon(place));
            if place.kind == Kind::Unfound {
                ui.hud.disc(Disc { center: at, radius: large * 0.5 }, [0.0, 0.0, 0.0, 0.55], 0.0);
            }
            if place.kind == Kind::Warpstone {
                ui.hud.label(at + Vec2::new(0.0, large * 0.8), Face::Bold, 12.0, WHITE, &name(place));
            }
            // As much as a finger covers.
            if let Some(away) = tapped.map(|tap| at.distance(tap)).filter(|away| *away < 24.0)
                && nearest.is_none_or(|(best, _)| away < best)
            {
                nearest = Some((away, place.id));
            }
        }
        ui.hud.clip = outside;
        self.overlay(game, ui, body, look);
        if let Some((_, id)) = nearest {
            self.chosen = Some(id);
        }

        let mut row = side.top(ROW);
        let third = (row.size().x - 2.0 * GAP) / 3.0;
        let mut zoom = |ui: &mut Ui, label: &str, by: f32| {
            let pressed = ui.button(row.left(third), label);
            row.left(GAP);
            if pressed {
                look.metres = (look.metres * by).clamp(NEAREST, WIDEST);
            }
        };
        zoom(ui, "+", 0.625);
        zoom(ui, "-", 1.6);
        if ui.button(row, "Me") {
            look.middle = feet;
        }
        side.top(GAP);
        self.look = Some(look);
        self.unstuck(game, ui, side.bottom(ROW));
        side.bottom(GAP);

        let Some(place) = self.places.iter().find(|place| self.chosen == Some(place.id)) else {
            return self.stones(ui, side);
        };
        let mut foot = side.bottom(ROW);
        side.bottom(GAP);
        if ui.button(foot.left((foot.size().x - GAP) * 0.5), "All places") {
            self.chosen = None;
            return;
        }
        foot.left(GAP);
        ui.line(side.top(26.0), Face::Bold, 16.0, GOLD, &name(place), 0.0);
        let away = Vec3::from(place.at).distance(game.player.feet);
        let mut about = text(place.about).unwrap_or_default();
        if place.kind == Kind::Warpstone {
            // The server's words are for the button of the original's map.
            about = "You found this warpstone, so you can travel here.".into();
        } else if place.kind == Kind::Unfound {
            about = "You have not found this warpstone yet. Walk up to it once, and you can travel here.".into();
        }
        ui.text(side.top(20.0), FAINT, &format!("{away:.0} m away"));
        ui.paragraph(side, WHITE, &about);
        if ui.button_if(place.travel, foot, "Travel") {
            game.send(&map::travel(place.id));
            game.close(ATLAS);
        }
    }

    /// The warpstones by name, those found first.
    fn stones(&mut self, ui: &mut Ui, mut side: Rect) {
        let mut stones: Vec<_> = self.places.iter().filter(|place| matches!(place.kind, Kind::Warpstone | Kind::Unfound)).collect();
        if stones.is_empty() {
            ui.paragraph(side, FAINT, "You can travel from the open world only.");
            return;
        }
        stones.sort_by_key(|place| (place.kind == Kind::Unfound, name(place)));
        ui.line(side.top(24.0), Face::Bold, 16.0, GOLD, "Warpstones", 0.0);
        let mut chosen = None;
        ui.list("map.stones", side, stones.len(), ROW, |ui, i, row| {
            let right = if stones[i].kind == Kind::Unfound { "?" } else { "" };
            if ui.item(row, Some(&icon(stones[i])), &name(stones[i]), right) {
                chosen = Some((stones[i].id, stones[i].at));
            }
        });
        if let Some((id, [x, _, z])) = chosen {
            self.chosen = Some(id);
            if let Some(look) = &mut self.look {
                look.middle = Vec2::new(x, z);
            }
        }
    }

    fn unstuck(&mut self, game: &mut Game, ui: &mut Ui, place: Rect) {
        if let Some(race) = ways::race(&self.zone) {
            return ui.line(place, Face::Body, TEXT, FAINT, &format!("Leave the {race} first."), 0.5);
        }
        let label = if self.unsure { "Yes, bring me to safety" } else { "I am stuck" };
        if ui.button(place, label) {
            if std::mem::replace(&mut self.unsure, true) {
                self.unsure = false;
                game.send(&map::safety());
                game.close(ATLAS);
            }
        }
    }
}

impl Feature for Map {
    fn name(&self) -> &'static str {
        "map"
    }

    fn wants(&self) -> &'static [Op] {
        &[map::PLACES, map::SCRIPT, map::PATH]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if let Some(places) = map::places(packet) {
            // Another place gets the server's bare list: the open world's places, every warpstone as if found.
            self.places = if self.open { places } else { Vec::new() };
        } else if map::opens(packet) {
            game.open(ATLAS);
        } else if let Some(path) = map::path(packet) {
            self.path = path.into_iter().map(Vec3::from).collect();
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        if let Event::Zone(zone) = event {
            self.open = zone.id == OPEN_WORLD;
            if self.zone != zone.name || !self.open {
                self.places.clear();
            }
            self.zone = zone.name.clone();
            self.tiles.enter(&game.cast.library, &zone.name, self.open);
            (self.look, self.chosen, self.goal) = (None, None, None);
            self.path.clear();
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        self.wait -= game.dt;
        let goal = goal(game);
        let moved = match (goal, self.goal) {
            (Some(now), Some(before)) => now.distance(before) > 2.0,
            (now, before) => now.is_some() != before.is_some(),
        };
        if moved {
            self.path.clear();
            (self.goal, self.wait) = (goal, 0.0);
        }
        game.desk.ahead = None;
        let Some(goal) = goal else { return };
        let away = goal.distance(game.player.feet);
        if self.wait <= 0.0 && away > 8.0 && away < map::PATH_REACH - 5.0 {
            self.wait = PATH_S;
            let me = game.me();
            game.send(&map::ask_path(me, game.player.feet.to_array(), goal.to_array()));
        }
        if away <= 8.0 {
            self.path.clear();
        }
        game.desk.ahead = next(&self.path, game.player.feet);
        if game.desk.mode() == Mode::Walk {
            self.trail(game);
        }
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        /// (R) On a lower screen the goals of a battle have no room under this map.
        const LOW: f32 = 360.0;
        let room = !game.desk.goals || ui.safe().size().y >= LOW;
        if game.desk.mode() == Mode::Walk && room && !self.tiles.is_empty() {
            self.small(game, ui);
        }
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        self.atlas(game, ui);
    }

    fn closed(&mut self, _: &mut Game, _: &'static str) {
        (self.look, self.chosen, self.held, self.unsure) = (None, None, None, false);
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Map", icon: Icon::file("icon_ui_gamedock_atlas.dds"), screen: ATLAS })
    }
}
