//! The look of the creator's screens: the original's own frames and buttons, cut to any size, and a die.
//! Until a picture is loaded, or where the player's copy has none, plain shapes in its colours stand there.
use crate::{
    fonts::Face,
    hud::{Color, Cut, GOLD, Rect, WHITE},
    icons::{Icon, Picture},
    input::Disc,
    ui::Ui,
};
use glam::Vec2;
use std::sync::Arc;

/// A plate to press, or the ground of a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plate {
    /// The one main button of a screen.
    Main,
    Surprise,
    Quiet,
    /// A tab or a row with a place for a picture at the left.
    Tab,
    TabOn,
    Panel,
}

pub const DARK: Color = [0.24, 0.15, 0.07, 1.0];
const PALE: Color = [1.0, 1.0, 1.0, 0.75];

impl Plate {
    /// The picture, how it is cut, and the colour that stands in for it.
    fn art(self) -> (&'static str, Cut, Color) {
        let cut = |size: [f32; 2], from: [f32; 2], to: [f32; 2], edges| {
            Cut { size: size.into(), part: Rect { min: from.into(), max: to.into() }, edges }
        };
        let small = [128.0, 64.0];
        match self {
            Self::Main => {
                ("img9629632192855356384.dds", cut(small, [0.0, 1.0], [128.0, 64.0], [20.0, 0.0, 20.0, 0.0]), [0.45, 0.70, 0.08, 1.0])
            }
            Self::Surprise => {
                ("img15467410539333629470.dds", cut(small, [2.0, 5.0], [126.0, 54.0], [20.0, 0.0, 20.0, 0.0]), [0.95, 0.55, 0.05, 1.0])
            }
            Self::Quiet => {
                ("img1309640962951281998.dds", cut(small, [2.0, 5.0], [125.0, 52.0], [20.0, 0.0, 20.0, 0.0]), [0.80, 0.68, 0.52, 1.0])
            }
            Self::Tab => {
                ("img2888821905383719743.dds", cut(small, [2.0, 5.0], [125.0, 52.0], [42.0, 0.0, 20.0, 0.0]), [0.80, 0.68, 0.52, 1.0])
            }
            Self::TabOn => {
                ("img16157727897602160534.dds", cut(small, [1.0, 5.0], [126.0, 53.0], [42.0, 0.0, 20.0, 0.0]), [0.05, 0.45, 0.80, 1.0])
            }
            Self::Panel => {
                let edges = [36.0, 36.0, 36.0, 66.0];
                ("img4008851107279223704.dds", cut([512.0; 2], [0.0; 2], [512.0; 2], edges), [0.27, 0.40, 0.58, 1.0])
            }
        }
    }

    fn ink(self) -> Color {
        if matches!(self, Self::Quiet | Self::Tab) { DARK } else { WHITE }
    }
}

/// The plate alone.
pub fn plate(ui: &mut Ui, rect: Rect, plate: Plate, color: Color) {
    let (file, cut, plain) = plate.art();
    let Some(picture) = ui.picture(&Icon::file(file)) else {
        let [r, g, b, a] = color;
        return ui.hud.rounded(rect, 10.0, [plain[0] * r, plain[1] * g, plain[2] * b, a]);
    };
    // A button's height is stretched as a whole, for its shine runs from the top to the bottom.
    let scale = if plate == Plate::Panel { 0.42 } else { rect.size().y / cut.part.size().y };
    ui.hud.frame(rect, &picture, cut, scale, color);
}

pub fn panel(ui: &mut Ui, rect: Rect) {
    ui.block(rect);
    plate(ui, rect, Plate::Panel, WHITE);
}

fn ink(ui: &mut Ui, color: Color, write: impl FnOnce(&mut Ui, Color)) {
    ui.hud.shadow = color != DARK;
    write(ui, color);
    ui.hud.shadow = true;
}

/// A button in the original's look. `beside` draws something before the words, in a square at the left.
pub fn button_with(ui: &mut Ui, rect: Rect, look: Plate, on: bool, label: &str, beside: Option<&mut dyn FnMut(&mut Ui, Rect)>) -> bool {
    let draw = |ui: &mut Ui, down: bool| {
        let rect = if down { Rect { min: rect.min + Vec2::new(0.0, 1.5), max: rect.max + Vec2::new(0.0, 1.5) } } else { rect };
        let color = match (on, down) {
            (false, _) => [0.62, 0.66, 0.72, 0.85],
            (_, true) => [0.82, 0.82, 0.82, 1.0],
            _ => WHITE,
        };
        plate(ui, rect, look, color);
        let em = (rect.size().y * if look == Plate::Main { 0.44 } else { 0.38 }).min(26.0);
        let mut words = rect.shrink(rect.size().y * 0.18);
        // The lower rim is thicker than the upper one.
        words.max.y -= rect.size().y * 0.04;
        let wide = ui.hud.width(Face::Title, em, label);
        if let Some(beside) = beside {
            let side = words.size().y;
            words.right(4.0);
            let spare = (words.size().x - side - 6.0 - wide).max(0.0) * 0.5;
            words.left(spare);
            beside(ui, words.left(side));
            words.left(6.0);
            words.right(spare);
        }
        ink(ui, if on { look.ink() } else { PALE }, |ui, color| ui.line(words, Face::Title, em, color, label, 0.5));
    };
    if on {
        return ui.touch(rect, label, draw);
    }
    draw(ui, false);
    ui.cover(rect);
    false
}

pub fn button(ui: &mut Ui, rect: Rect, look: Plate, label: &str) -> bool {
    button_with(ui, rect, look, true, label, None)
}

/// A tab with a picture in its frame; `picture` draws that.
pub fn tab(ui: &mut Ui, rect: Rect, on: bool, label: &str, picture: impl FnOnce(&mut Ui, Rect)) -> bool {
    ui.touch(rect, label, |ui, down| {
        let look = if on { Plate::TabOn } else { Plate::Tab };
        plate(ui, rect, look, if down { [0.85, 0.85, 0.85, 1.0] } else { WHITE });
        // Where the frame is in the original's picture; ours stands out of it a little.
        let one = rect.size().y / 47.0;
        picture(ui, Rect::around(rect.min + Vec2::new(21.5, 21.5) * one, Vec2::splat(33.0 * one)));
        let mut words = rect;
        words.left(41.0 * one);
        words.right(8.0 * one);
        words.max.y -= 3.0 * one;
        ink(ui, look.ink(), |ui, color| ui.line(words, Face::Title, 15.5 * one.clamp(0.95, 1.4), color, label, 0.0));
    })
}

/// A round thing to choose: a rim, golden when it is chosen, around what `inside` draws.
pub fn medal(ui: &mut Ui, disc: Disc, chosen: bool, label: &str, inside: impl FnOnce(&mut Ui, Disc)) -> bool {
    let rect = Rect::around(disc.center, Vec2::splat(disc.radius * 2.0));
    ui.touch(rect, label, |ui, down| {
        let rim = if chosen { 4.0 } else { 2.5 };
        let shade = Disc { center: disc.center + Vec2::new(0.0, 1.5), radius: disc.radius + 1.0 };
        ui.hud.disc(shade, [0.02, 0.06, 0.14, 0.55], 0.0);
        ui.hud.disc(disc, if chosen { GOLD } else { [0.86, 0.91, 0.97, 1.0] }, 0.0);
        let inner = Disc { radius: disc.radius - rim, ..disc };
        ui.hud.disc(inner, [0.20, 0.36, 0.55, 1.0], 0.0);
        inside(ui, inner);
        if down {
            ui.hud.disc(inner, [0.0, 0.0, 0.0, 0.25], 0.0);
        }
    })
}

/// A portrait, or a turning ring while it is painted.
pub fn face(ui: &mut Ui, disc: Disc, picture: Option<&Arc<Picture>>, time: f32) {
    match picture {
        Some(picture) => ui.hud.round_picture(disc, picture, WHITE),
        None => {
            for i in 0u8..3 {
                let way = Vec2::from_angle(time * 3.0 + f32::from(i) * 2.1) * disc.radius * 0.4;
                let dot = Disc { center: disc.center + way, radius: disc.radius * 0.1 };
                ui.hud.disc(dot, [1.0, 1.0, 1.0, 0.35 + 0.2 * f32::from(i)], 0.0);
            }
        }
    }
}

/// A drop of colour with a shine.
pub fn drop(ui: &mut Ui, disc: Disc, [r, g, b, a]: Color) {
    ui.hud.disc(disc, [r * 0.72, g * 0.72, b * 0.72, a], 0.0);
    let light = Disc { center: disc.center - Vec2::splat(disc.radius * 0.06), radius: disc.radius * 0.88 };
    ui.hud.disc(light, [r, g, b, a], 0.0);
    let shine = Disc { center: disc.center - Vec2::new(0.32, 0.38) * disc.radius, radius: disc.radius * 0.24 };
    ui.hud.disc(shine, [1.0, 1.0, 1.0, 0.45], 0.0);
}

/// A die that shows `pips` and is turned by `angle`.
pub fn die(ui: &mut Ui, rect: Rect, pips: usize, angle: f32) {
    let middle = rect.center();
    let side = rect.size().min_element() * 0.84;
    ui.hud.turn = Some((middle, angle));
    let body = Rect::around(middle, Vec2::splat(side));
    ui.hud.rounded(Rect { min: body.min + 1.0, max: body.max + 1.0 }, side * 0.24, [0.35, 0.14, 0.0, 0.7]);
    ui.hud.rounded(body, side * 0.24, WHITE);
    const PLACES: [&[[f32; 2]]; 6] = [
        &[[0.0, 0.0]],
        &[[-1.0, -1.0], [1.0, 1.0]],
        &[[-1.0, -1.0], [0.0, 0.0], [1.0, 1.0]],
        &[[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]],
        &[[-1.0, -1.0], [1.0, -1.0], [0.0, 0.0], [-1.0, 1.0], [1.0, 1.0]],
        &[[-1.0, -1.0], [1.0, -1.0], [-1.0, 0.0], [1.0, 0.0], [-1.0, 1.0], [1.0, 1.0]],
    ];
    for at in PLACES[pips.clamp(1, 6) - 1] {
        let center = middle + Vec2::from(*at) * side * 0.26;
        ui.hud.disc(Disc { center, radius: side * 0.1 }, [0.78, 0.25, 0.02, 1.0], 0.0);
    }
    ui.hud.turn = None;
}

/// Stars that fly out from `middle`; `share` of their way is done.
pub fn stars(ui: &mut Ui, middle: Vec2, reach: f32, share: f32) {
    const STARS: u8 = 16;
    let Some(star) = ui.picture(&Icon::file("ui_ability_desc_panel_star_shine_sm1.dds")) else { return };
    let out = 1.0 - (1.0 - share).powi(3);
    for i in 0..STARS {
        let i = f32::from(i);
        // By the golden angle, so that they neither meet nor stand in rows.
        let way = Vec2::from_angle(i * 2.4) * Vec2::new(0.8, 1.0) * (0.55 + 0.45 * (i * 0.37).fract());
        let at = middle + way * reach * out + Vec2::new(0.0, share * share * 30.0);
        let size = (9.0 + 9.0 * (i * 0.61).fract()) * (1.2 - share);
        ui.hud.turn = Some((at, i + share * 3.0));
        ui.hud.picture(Rect::around(at, Vec2::splat(size * 1.6)), &star, [1.0, 1.0, 1.0, (2.0 - 2.0 * share).min(1.0)]);
    }
    ui.hud.turn = None;
}
