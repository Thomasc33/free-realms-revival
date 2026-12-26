//! The small map of a kart track with a dot for every racer, as the client's `race_mini_map.gfx` draws it.
//! Derbies have none there either.
use crate::{hud::{Color, Rect}, icons::Icon, input::Disc, ui::Ui};
use glam::{Vec2, Vec3};

/// The movie's `initMap`: two places of the world and where they are on the picture.
struct Track {
    picture: &'static str,
    /// Of the picture in the movie. The file is stretched to a square.
    size: Vec2,
    world: [Vec2; 2],
    shown: [Vec2; 2],
}

const fn track(picture: &'static str, size: [f32; 2], world: [[f32; 2]; 2], shown: [[f32; 2]; 2]) -> Track {
    let [a, b] = world;
    let [c, d] = shown;
    Track {
        picture,
        size: Vec2::from_array(size),
        world: [Vec2::from_array(a), Vec2::from_array(b)],
        shown: [Vec2::from_array(c), Vec2::from_array(d)],
    }
}

/// By the map's number in the server's settings of a race (33/34), from 1. The movie has two more,
/// whose numbers contradict each other; no race has them.
const TRACKS: [Track; 5] = [
    track("img12307163695463237259.dds", [248.0, 191.0], [[356.0, -817.0], [630.0, -401.0]], [[47.0, 3.0], [154.0, 167.0]]),
    track("img6068223396365036878.dds", [248.0, 191.0], [[595.0, -570.0], [277.0, -446.0]], [[195.0, 69.0], [30.0, 125.0]]),
    track("img4652985770558251513.dds", [191.0, 248.0], [[738.0, -720.0], [439.0, -166.0]], [[110.0, 88.0], [22.0, 231.0]]),
    track("img16581954987732818107.dds", [248.0, 191.0], [[514.0, -411.0], [200.0, -293.0]], [[157.0, 51.0], [21.0, 103.0]]),
    track("img2818675995622479878.dds", [191.0, 248.0], [[490.0, -175.0], [576.0, -872.0]], [[87.0, 226.0], [114.0, 16.0]]),
];

impl Track {
    fn of(map: u32) -> Option<&'static Self> {
        TRACKS.get((map as usize).checked_sub(1)?)
    }

    /// A place of the world on the picture, 0 to 1 within it: the picture's right is z, its top x.
    fn find(&self, at: Vec3) -> Vec2 {
        let [from, to] = self.world;
        let scale = self.shown[0].distance(self.shown[1]) / from.distance(to);
        (self.shown[0] + (Vec2::new(at.z, -at.x) - from) * scale) / self.size
    }
}

const ME: Color = [1.0, 0.82, 0.2, 1.0];
const THEM: Color = [0.95, 0.3, 0.25, 1.0];
const RIM: Color = [0.03, 0.06, 0.12, 0.9];

/// Everybody on the track, the player last. Nothing for a track without a map.
pub fn draw(ui: &mut Ui, map: u32, racers: impl Iterator<Item = Vec3>, me: Option<Vec3>) {
    let Some(track) = Track::of(map) else { return };
    // Above the thumb that steers.
    let long = (ui.screen.size.y * 0.29).clamp(96.0, 190.0);
    let size = track.size * (long / track.size.max_element());
    let place = Rect::new(ui.safe().min + Vec2::new(0.0, 18.0), size);
    ui.hold(place);
    let from = ui.hud.layer.vertices.len();
    ui.icon(Rect::new(place.min, Vec2::splat(long)), &Icon::file(track.picture));
    // An icon keeps the shape of its file.
    let corner = place.min * ui.screen.scale;
    for vertex in &mut ui.hud.layer.vertices[from..] {
        let at = corner + (Vec2::from_array(vertex.position) - corner) * size / long;
        vertex.position = at.to_array();
    }
    let dots = racers.map(|at| (at, THEM, 3.5)).chain(me.map(|at| (at, ME, 5.0)));
    for (at, color, radius) in dots {
        let share = track.find(at);
        if !share.is_finite() {
            continue;
        }
        let center = place.min + share.clamp(Vec2::ZERO, Vec2::ONE) * size;
        ui.hud.disc(Disc { center, radius: radius + 1.5 }, RIM, 0.0);
        ui.hud.disc(Disc { center, radius }, color, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_places_of_a_track_are_where_the_movie_has_them() {
        for track in &TRACKS {
            for (world, shown) in track.world.iter().zip(track.shown) {
                let found = track.find(Vec3::new(-world.y, 0.0, world.x)) * track.size;
                assert!(found.distance(shown) < 12.0, "{}: {found} and {shown}", track.picture);
            }
        }
        // The grid of the first track, at the start of its long straight.
        let grid = TRACKS[0].find(Vec3::new(795.0, 85.0, 365.0));
        assert!(grid.x < 0.3 && grid.y < 0.1, "{grid}");
        assert!(Track::of(0).is_none() && Track::of(6).is_none() && Track::of(u32::MAX).is_none());
    }
}
