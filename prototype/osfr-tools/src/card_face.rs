//! The small round portraits at the card table. The card window (`FreeRealmsTCG.dll`) starts every
//! portrait as a black shape (`1048dc50`) and replaces it only when the server sends a picture
//! (`1048d940`). The player's own picture comes from the client itself
//! (`card_service::UPLOAD_AVATAR_IMAGE`); this is the picture for everybody else.
use crate::portrait_upload::{HEADSHOT, rebuild_png, write_png};
use std::sync::OnceLock;

/// The client's own 70x70 picture, checked and written again.
pub fn uploaded(image: &[u8]) -> Result<Vec<u8>, &'static str> {
    rebuild_png(image, HEADSHOT)
}

/// (R) Our own drawing: a light head and shoulders before a blue sky.
pub fn stand_in() -> &'static [u8] {
    static IMAGE: OnceLock<Vec<u8>> = OnceLock::new();
    IMAGE.get_or_init(draw)
}

fn draw() -> Vec<u8> {
    const SKY: [[f32; 3]; 2] = [[112.0, 196.0, 240.0], [28.0, 92.0, 170.0]];
    const FIGURE: [[f32; 3]; 2] = [[255.0, 250.0, 232.0], [236.0, 206.0, 140.0]];
    /// Samples per pixel and direction, for smooth edges.
    const FINE: u32 = 4;
    let (width, height) = HEADSHOT;
    let inside = |x: f32, y: f32, (cx, cy, rx, ry): (f32, f32, f32, f32)| {
        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
    };
    let mut rows = Vec::with_capacity(((width * 3 + 1) * height) as usize);
    for y in 0..height {
        rows.push(0);
        let down = y as f32 / height as f32;
        for x in 0..width {
            let hits = (0..FINE * FINE)
                .filter(|sample| {
                    let at = |pixel: u32, step: u32| {
                        (pixel as f32 + (step as f32 + 0.5) / FINE as f32) * 70.0 / width as f32
                    };
                    let (x, y) = (at(x, sample % FINE), at(y, sample / FINE));
                    inside(x, y, (35.0, 27.0, 12.0, 14.0)) || inside(x, y, (35.0, 66.0, 23.0, 22.0))
                })
                .count();
            let cover = hits as f32 / (FINE * FINE) as f32;
            for channel in 0..3 {
                let shade = |pair: [[f32; 3]; 2]| {
                    pair[0][channel] + (pair[1][channel] - pair[0][channel]) * down
                };
                rows.push((shade(SKY) * (1.0 - cover) + shade(FIGURE) * cover) as u8);
            }
        }
    }
    write_png(HEADSHOT, 2, &rows)
}
