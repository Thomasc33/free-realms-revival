//! A clip of a game on the player's own body, in place of the one the app chose for this frame.
use crate::feature::Game;
use std::sync::Arc;

#[derive(Default)]
pub struct Clips {
    /// The body whose clips are being read.
    rig: usize,
}

impl Clips {
    /// Read these clips once for the body the player has now.
    pub fn load(&mut self, game: &mut Game, clips: &'static [&'static str]) {
        let library = game.cast.library.clone();
        let Some(body) = game.cast.own() else { return };
        let rig = Arc::as_ptr(&body.rig) as usize;
        if std::mem::replace(&mut self.rig, rig) != rig {
            let rig = body.rig.clone();
            std::thread::spawn(move || clips.iter().for_each(|clip| rig.load_clip(&library, clip)));
        }
    }

    /// Show the clip as it is `age` seconds after its start. Call it from `hud`: the app has chosen
    /// its own clip by then and has not drawn yet.
    pub fn show(&self, game: &mut Game, clip: &str, once: bool, age: f32) {
        if let Some(body) = game.cast.own()
            && body.play(clip, once)
        {
            body.advance(age);
        }
    }
}
