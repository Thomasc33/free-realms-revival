//! Sound for the app: `fr-sound` with the player's volumes, which are kept beside the save.
//!
//! A feature plays a sound of the client's table with `game.cast.sound.play(id, At::Actor(guid))`,
//! `At::Point(place)` or `At::Everywhere`.
use crate::actor::Character;
use fr_assets::Packs;
use fr_sound::{Audio, Handle, Listener, Volumes};
use glam::Vec3;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub use fr_sound::{At, Out};

/// Seconds after the last change of a volume until it is written down, so that a drag is one file.
const SAVE: f32 = 1.0;
/// The same after that failed.
const TRY_AGAIN: f32 = 30.0;

/// Without files or a place to be heard it is silent, and everything still answers.
#[derive(Default)]
pub struct Sound {
    audio: Option<Audio>,
    file: Option<PathBuf>,
    hidden: bool,
    /// The game's, 0 to 24: it decides between birds and owls.
    pub hour: f32,
    fight: bool,
    /// Seconds until changed volumes are written down.
    unsaved: Option<f32>,
}

impl Sound {
    /// The packs are opened once more, so that music never waits for a picture that is being read.
    pub fn start(client: &Path, out: &Option<Out>, save: Option<&Path>) -> Self {
        let Some(out) = out else { return Self::default() };
        let packs = Packs::open(client).inspect_err(|error| log::error!("no sound: {error}")).ok();
        let mut audio = packs.map(|packs| Audio::start(Arc::new(packs), out));
        let file = save.map(|save| save.join("volumes.txt"));
        if let (Some(audio), Some(file)) = (&mut audio, &file)
            && let Ok(text) = std::fs::read_to_string(file)
        {
            audio.sounds.volumes = parse(&text);
        }
        if let Some(audio) = &mut audio {
            // The controls stay those of a fight for some seconds after it, which is long enough.
            audio.sounds.combat_hold = 0.0;
        }
        Self { audio, file, hidden: false, hour: 12.0, fight: false, unsaved: None }
    }

    /// Play a sound; what comes back ends it or asks about it. `None`: there is nothing to hear.
    pub fn play(&mut self, id: u32, at: At) -> Option<Handle> {
        self.audio.as_mut()?.sounds.play(id, at)
    }

    /// The same by the client's name for it, such as `UI_ButtonPress`.
    pub fn play_named(&mut self, name: &str, at: At) -> Option<Handle> {
        self.audio.as_mut()?.sounds.play_named(name, at)
    }

    /// What is heard of a composite effect, by the number the server sends. The picture of it is
    /// somebody else's work.
    pub fn effect(&mut self, id: u32, at: At) -> Option<Handle> {
        self.audio.as_mut()?.sounds.effect(id, at)
    }

    /// End a sound, with its own fade.
    pub fn stop(&mut self, handle: Handle) {
        if let Some(audio) = &mut self.audio {
            audio.sounds.stop(handle);
        }
    }

    pub fn is_playing(&self, handle: Handle) -> bool {
        self.audio.as_ref().is_some_and(|audio| audio.sounds.is_playing(handle))
    }

    /// The music of a fight, where the place has some, until it is over or the player leaves the place.
    /// While a feature holds `Mode::Fight` it plays without this call.
    pub fn fight(&mut self, on: bool) {
        self.fight = on;
    }

    /// Headphones were pulled out: the game is silent until some are back, or [`Self::aloud`].
    pub fn is_pulled(&self) -> bool {
        self.audio.as_ref().is_some_and(Audio::is_pulled)
    }

    /// The player wants to hear it through the speaker.
    pub fn aloud(&self) {
        self.audio.iter().for_each(Audio::aloud);
    }

    pub fn volumes(&self) -> Option<Volumes> {
        Some(self.audio.as_ref()?.sounds.volumes)
    }

    pub fn set_volumes(&mut self, volumes: Volumes) {
        if let Some(audio) = &mut self.audio
            && audio.sounds.volumes != volumes
        {
            audio.sounds.volumes = volumes;
            self.unsaved = Some(SAVE);
        }
    }

    /// It happens by itself a moment after the last change.
    pub fn save_volumes(&mut self) {
        if self.unsaved.take().is_none() {
            return;
        }
        let (Some(Volumes { music, effects }), Some(file)) = (self.volumes(), &self.file) else { return };
        // Beside it first: a full disk must not cost the old ones.
        let new = file.with_extension("new");
        let written = std::fs::write(&new, format!("music {music:.2}\neffects {effects:.2}\n"));
        if let Err(error) = written.and_then(|()| std::fs::rename(&new, file)) {
            log::warn!("{}: {error}", file.display());
            self.unsaved = Some(TRY_AGAIN);
        }
    }

    /// The server is gone: loops and effects of the features end, music and ambience go on.
    pub fn leave_place(&mut self) {
        self.fight = false;
        if let Some(audio) = &mut self.audio {
            audio.sounds.leave_place();
        }
    }

    /// The same for another place, and its own music and ambience.
    pub fn enter_zone(&mut self, zone: &str, sky: &str) {
        self.fight = false;
        if let Some(audio) = &mut self.audio {
            audio.sounds.enter_zone(zone, sky);
        }
    }

    /// Another sky, whose birds and owls may keep other hours.
    pub fn under(&mut self, sky: &str) {
        if let Some(audio) = &mut self.audio {
            audio.sounds.under(sky);
        }
    }

    /// The player stands somewhere in the zone: from now on its places are heard.
    pub fn arrive(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.sounds.arrive();
        }
    }

    /// The app leaves the screen. The next [`Sound::update`] brings the sound back.
    pub fn leave(&mut self) {
        self.save_volumes();
        if let Some(audio) = &mut self.audio {
            audio.leave();
        }
    }

    /// The window is covered or minimised, and silent, while its game goes on; or it shows again.
    pub fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
        if hidden {
            self.leave();
        }
    }

    /// An actor is here, for sounds that are played at it.
    pub fn locate(&mut self, guid: u64, feet: Vec3) {
        if let Some(audio) = &mut self.audio {
            audio.sounds.locate(guid, feet.to_array());
        }
    }

    /// An actor is here and does this: its steps, its voice, and what always sounds at it.
    pub fn actor(&mut self, guid: u64, feet: Vec3, body: &Character) {
        if let Some(audio) = &mut self.audio {
            let (slot, time) = body.moment();
            audio.sounds.actor(guid, &body.sounds, feet.to_array(), slot, time);
        }
    }

    /// Something that stands in the world and sounds.
    pub fn thing(&mut self, key: u64, place: Vec3, sounds: &Arc<fr_sound::ActorSounds>) {
        if let Some(audio) = &mut self.audio {
            audio.sounds.actor(key, sounds, place.to_array(), "", 0.0);
        }
    }

    /// Once per frame, after everything else. `yaw` is where the camera looks, `fight` whether the
    /// controls are those of a fight.
    pub fn update(&mut self, dt: f32, ears: Vec3, yaw: f32, fight: bool) {
        if let Some(left) = &mut self.unsaved {
            *left -= dt;
            if *left <= 0.0 {
                self.save_volumes();
            }
        }
        if let Some(audio) = &mut self.audio {
            if !self.hidden {
                audio.resume();
            }
            audio.sounds.set_combat(fight || self.fight);
            let (sin, cos) = yaw.sin_cos();
            audio.update(dt, Listener { position: ears.to_array(), right: [-sin, 0.0, cos] }, self.hour);
        }
    }

    pub fn summary(&self) -> String {
        let Some(audio) = &self.audio else { return "no sound".into() };
        let ((areas, ambience, music), stats) = (audio.sounds.place(), audio.sounds.stats());
        let (voices, late) = (stats.voices(), stats.late());
        format!("ambience {ambience:?}, music {music:?} in {areas:?}; {voices} voices, {late} late frames")
    }
}

fn parse(text: &str) -> Volumes {
    let mut volumes = Volumes::default();
    for (name, value) in text.lines().filter_map(|line| line.split_once(' ')) {
        let Some(value) = value.trim().parse().ok().filter(|v| (0.0..=1.0).contains(v)) else { continue };
        match name {
            "music" => volumes.music = value,
            "effects" => volumes.effects = value,
            _ => {}
        }
    }
    volumes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_outlive_the_app() {
        let folder = std::env::temp_dir().join(format!("fr-volumes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        fr_assets::write_pack(&folder.join("Assets_000.pack"), &[("a.txt".into(), vec![1])]).unwrap();
        let start = || Sound::start(&folder, &Some(Out::File(folder.join("heard.wav"))), Some(&folder));
        let chosen = Volumes { music: 0.2, effects: 0.55 };
        let mut sound = start();
        assert_eq!(sound.volumes(), Some(Volumes::default()));
        sound.set_volumes(chosen);
        // The screen stays open, and the app is ended without a word.
        (0..70).for_each(|_| sound.update(1.0 / 60.0, Vec3::ZERO, 0.0, false));
        std::mem::forget(sound);
        assert_eq!(start().volumes(), Some(chosen));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
