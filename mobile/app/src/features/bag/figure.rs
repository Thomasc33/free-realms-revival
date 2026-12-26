//! The player's own figure beside a window: to turn with a finger, and to try on what a shop sells
//! before it is bought. Trying on changes only what this screen draws; the server hears nothing.
use crate::{
    feature::Game,
    hud::{Color, Rect},
    stage::Shot,
    ui::Ui,
};
use fr_assets::xml;
use freerealms_net::{Actor, Event, wire::items::Definition};
use glam::Vec3;
use std::collections::HashMap;

#[derive(Default)]
pub struct Figure {
    /// How far the player has turned it.
    turned: f32,
    /// The way from it to the camera, as a heading: a free one, found when it is first shown.
    side: Option<f32>,
    last: Option<f32>,
    /// The body the server last gave the player.
    own: Option<Box<Actor>>,
    /// The item tried on and its colour, with the body that wears it.
    tried: Option<(i32, i32, Box<Actor>)>,
}

impl Figure {
    /// Show the player in the free part of the screen, turned to the camera.
    pub fn show(&mut self, game: &mut Game, ui: &mut Ui, free: Rect) {
        match ui.drag(free) {
            Some(drag) => {
                self.turned += (drag.at.x - self.last.unwrap_or(drag.from.x)) * 0.012;
                self.last = (!drag.dropped).then_some(drag.at.x);
            }
            None => self.last = None,
        }
        const FOV: f32 = 0.7;
        const FAR: f32 = 4.8;
        let size = ui.screen.size;
        let middle = game.player.feet + Vec3::Y * 0.95;
        let way = |yaw: f32| Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let ahead = game.player.yaw;
        let side = *self.side.get_or_insert_with(|| {
            // Some room to the left and right too.
            let free = |yaw: f32| game.free(middle, way(yaw), FAR);
            let room = |yaw: f32| free(yaw - 0.25).min(free(yaw)).min(free(yaw + 0.25));
            roomiest(ahead, FAR, room)
        });
        let out = way(side);
        let eye = middle + out * (game.free(middle, out, FAR) - 0.2).max(1.2) + Vec3::Y * 0.15;
        // Look past the player by as much as the free part lies beside the middle of the screen.
        let aside = (free.center().x / size.x.max(1.0) * 2.0 - 1.0) * (FOV * 0.5).tan() * size.x / size.y.max(1.0);
        let (sin, cos) = (-aside.atan()).sin_cos();
        let way = middle - eye;
        let way = Vec3::new(way.x * cos - way.z * sin, way.y, way.x * sin + way.z * cos);
        game.shoot(Shot { eye, target: eye + way, fov_y: FOV, alone: Some(side + self.turned) });
    }

    /// The server gave the player a body; what is being tried on goes on over it.
    pub fn hear(&mut self, game: &mut Game, event: &Event) {
        let Event::Own(actor) = event else { return };
        self.own = Some(actor.clone());
        if let Some((item, tint, tried)) = self.tried.take() {
            let worn = tried.attachments.last().cloned();
            self.tried = worn.map(|worn| (item, tint, dressed(actor, worn)));
            if let Some((.., tried)) = &self.tried {
                game.cast.dress_own(tried);
            }
        }
    }

    /// Wear this in this colour, or nothing but the player's own clothes. May be said every frame.
    pub fn try_on(&mut self, game: &mut Game, what: Option<(&Definition, i32)>) {
        let wanted = what.and_then(|(what, tint)| Some((what.id, tint, what.worn_look(tint)?)));
        if wanted.as_ref().map(|(item, tint, _)| (*item, *tint)) == self.tried.as_ref().map(|(item, tint, _)| (*item, *tint)) {
            return;
        }
        let Some(own) = &self.own else { return };
        self.tried = wanted.map(|(item, tint, look)| (item, tint, dressed(own, look)));
        game.cast.dress_own(self.tried.as_ref().map_or(own, |(.., tried)| tried));
    }

    /// The window is closed: own clothes, and the camera behind the player again.
    pub fn put_away(&mut self, game: &mut Game) {
        self.try_on(game, None);
        game.unshoot();
        (self.turned, self.last, self.side) = (0.0, None, None);
    }
}

/// The heading nearest to `ahead` with this much room, or else the one with the most.
fn roomiest(ahead: f32, enough: f32, room: impl Fn(f32) -> f32) -> f32 {
    let mut best = (ahead, 0.0);
    for step in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0] {
        let yaw = ahead + step * std::f32::consts::FRAC_PI_4;
        let room = room(yaw);
        if room >= enough {
            return yaw;
        }
        if room > best.1 {
            best = (yaw, room);
        }
    }
    best.0
}

/// The same body with one more piece, which is the last of its attachments.
fn dressed(own: &Actor, piece: osfr_tools::startup_world::NpcAttachment) -> Box<Actor> {
    let mut actor = own.clone();
    actor.attachments.retain(|worn| worn.slot != piece.slot);
    actor.attachments.push(piece);
    Box::new(actor)
}

/// The colours a shop offers: the client's palettes, by the number the server names.
#[derive(Default)]
pub struct Dyes {
    colors: HashMap<i32, Color>,
    palettes: Option<HashMap<u32, Vec<i32>>>,
}

impl Dyes {
    /// The colours of a palette, in the client's order; none for 0.
    pub fn of(&mut self, game: &Game, palette: u32) -> &[i32] {
        let colors = &mut self.colors;
        let palettes = self.palettes.get_or_insert_with(|| {
            let read = |name: &str| {
                let bytes = game.cast.library.read_loose(&format!("Resources/{name}"));
                bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
            };
            let (all, palettes) = parse(&read("Tints.xml"), &read("TintGroupMappings.txt"));
            *colors = all;
            palettes
        });
        palettes.get(&palette).map_or(&[], Vec::as_slice)
    }

    /// What a colour looks like, once a palette was asked for.
    pub fn color(&self, tint: i32) -> Option<Color> {
        self.colors.get(&tint).copied()
    }
}

fn parse(tints: &str, groups: &str) -> (HashMap<i32, Color>, HashMap<u32, Vec<i32>>) {
    let color = |tag: xml::Tag| {
        let part = |name: &str| tag.number(name).unwrap_or(0.0).clamp(0.0, 1.0);
        Some((tag.get("id")?.trim().parse().ok()?, [part("r"), part("g"), part("b"), 1.0]))
    };
    let colors: HashMap<i32, Color> = xml::tags(tints).filter_map(color).collect();
    let row = |line: &str| {
        let mut cells = line.split('^').map(|cell| cell.trim().parse::<i32>().ok());
        Some((u32::try_from(cells.next()??).ok()?, cells.next()??, cells.next()??))
    };
    let mut rows: Vec<_> = groups.lines().filter_map(row).filter(|(_, tint, _)| colors.contains_key(tint)).collect();
    rows.sort_by_key(|(palette, _, order)| (*palette, *order));
    let mut palettes: HashMap<u32, Vec<i32>> = HashMap::new();
    for (palette, tint, _) in rows {
        palettes.entry(palette).or_default().push(tint);
    }
    (colors, palettes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_camera_takes_a_free_side() {
        let wall = |yaw: f32| if yaw < 1.0 { 1.0 } else { 4.8 };
        assert_eq!(super::roomiest(0.0, 4.8, wall), std::f32::consts::FRAC_PI_2);
        assert_eq!(super::roomiest(3.0, 4.8, wall), 3.0);
        assert_eq!(super::roomiest(0.0, 9.0, |yaw| if yaw < 0.0 { 2.0 } else { 1.0 }), -std::f32::consts::FRAC_PI_4);
    }

    #[test]
    fn a_palette_has_the_known_colours_in_their_order() {
        let tints = r#"<Tints><TintVal id="5" r="0.5" g="1" b="0"/><TintVal id="6" r="7"/><TintVal/></Tints>"#;
        let (colors, palettes) = super::parse(tints, "#A^B^C\n1^6^2^\n1^5^1^\n1^99^3^\n-1^5^1\nx\n2^5\n");
        assert_eq!((colors[&5], colors[&6]), ([0.5, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]));
        assert_eq!((palettes.len(), &palettes[&1]), (1, &vec![5, 6]));
    }
}
