//! The device: opens it, brings it back when it is lost, and behaves on a phone.
//!
//! On iOS the session is `Ambient`: the silent switch silences the game, and it never stops another
//! app's music; while there is some, ours is silent. Cpal pauses for a call and goes on after it; the
//! watch here covers calls that end without the system saying so. When headphones are pulled out the
//! game falls silent, as music apps do, until some are back or the player wants it aloud.
use crate::{Listener, Mixer, Recording, Sounds, mixer::Stats};
use cpal::{
    ErrorKind,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use fr_assets::Packs;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

/// Without a call from the device for this long it counts as lost.
const LOST: Duration = Duration::from_secs(2);
/// The same when it said so itself.
const BROKEN: Duration = Duration::from_secs(1);
/// Each try to open it that brings nothing doubles the wait for the next one, up to this. It is also
/// how long the game may stay silent after a call.
const LONGEST: Duration = Duration::from_secs(5);
/// Between two looks at the device, the headphones and other apps' music.
const LOOK: Duration = Duration::from_millis(500);

/// Where it is heard.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Device,
    /// Nowhere: it goes into a WAV file, as fast as [`Audio::update`] says time passes.
    File(PathBuf),
}

/// Sound, from the tables to the speaker. Without a device, or without the player's files, it is
/// silent and everything else works.
pub struct Audio {
    pub sounds: Sounds,
    mixer: Arc<Mutex<Mixer>>,
    shared: Arc<Shared>,
    /// To the thread that has the device, if there is one.
    device: Option<Sender<Tell>>,
    /// Instead of a device.
    recording: Option<Recording>,
    away: bool,
}

/// What the thread with the device tells the app.
#[derive(Default)]
struct Shared {
    /// Another app plays music.
    other_music: AtomicBool,
    pulled: AtomicBool,
}

/// What the app and the device tell the thread that has the device.
enum Tell {
    /// Something changed.
    Look,
    Leave,
    Back,
    /// The player wants to hear it without headphones.
    Aloud,
    End,
}

impl Audio {
    /// Reads the tables, which takes a moment: do it while a loading screen shows. The device, which
    /// can take longer, is opened on a thread of its own.
    pub fn start(packs: Arc<Packs>, out: &Out) -> Self {
        let seed = std::time::UNIX_EPOCH.elapsed().map_or(1, |time| time.as_nanos() as u64);
        let (sounds, mixer, feeder) = Sounds::new(packs, seed);
        thread("sound", move || feeder.run());
        let (mixer, shared) = (Arc::new(Mutex::new(mixer)), Arc::<Shared>::default());
        let (mut device, mut recording) = (None, None);
        match out {
            Out::Device => {
                let (tell, told) = channel();
                let output = Output {
                    mixer: mixer.clone(),
                    stats: sounds.stats().clone(),
                    shared: shared.clone(),
                    tell: tell.clone(),
                    stream: None,
                    broken: Arc::default(),
                    ears: Ears::default(),
                };
                thread("sound device", move || output.run(&told));
                device = Some(tell);
            }
            Out::File(path) => match Recording::create(path) {
                Ok(file) => recording = Some(file),
                Err(e) => log::warn!("sound: {}: {e}", path.display()),
            },
        }
        Self { sounds, mixer, shared, device, recording, away: false }
    }

    /// Once a frame, see [`Sounds::update`].
    pub fn update(&mut self, dt: f32, listener: Listener, hour: f32) {
        self.sounds.other_music = self.shared.other_music.load(Relaxed);
        self.sounds.update(dt, listener, hour);
        if self.away {
            return;
        }
        if let Some(recording) = &mut self.recording {
            let mut heard = vec![0.0; (dt.clamp(0.0, 1.0) * Recording::RATE as f32) as usize * 2];
            self.mixer.lock().unwrap_or_else(|e| e.into_inner()).render(&mut heard, 2);
            if let Err(e) = recording.write(&heard) {
                log::warn!("sound: {e}");
            }
        }
    }

    fn tell(&self, what: Tell) {
        if let Some(device) = &self.device {
            // The thread is gone only if it never began.
            let _ = device.send(what);
        }
    }

    /// The app leaves the screen: nothing is heard, and everything stays where it is.
    pub fn leave(&mut self) {
        if !std::mem::replace(&mut self.away, true) {
            self.tell(Tell::Leave);
        }
    }

    /// It is back.
    pub fn resume(&mut self) {
        if std::mem::take(&mut self.away) {
            self.tell(Tell::Back);
        }
    }

    /// Headphones were pulled out, and the game is silent since.
    pub fn is_pulled(&self) -> bool {
        self.shared.pulled.load(Relaxed)
    }

    /// The player wants to hear it all the same.
    pub fn aloud(&self) {
        self.tell(Tell::Aloud);
    }

    /// Everything at once, whatever the volumes are.
    pub fn mute(&self, mute: bool) {
        self.sounds.stats().master.set(if mute { 0.0 } else { 1.0 });
    }

    pub fn is_running(&self) -> bool {
        self.device.is_some() && self.sounds.is_heard()
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // Closing a device takes a moment too, so nobody waits for it.
        self.tell(Tell::End);
    }
}

fn thread(name: &str, run: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
        log::warn!("sound: no thread, so no sound: {e}");
    }
}

/// Whether the player's headphones were pulled out.
#[derive(Default)]
struct Ears {
    on: bool,
    pulled: bool,
}

impl Ears {
    /// `on`: they are there now; `None` where nobody can tell.
    fn look(&mut self, on: Option<bool>) {
        let Some(on) = on else { return };
        self.pulled = !on && (self.pulled || self.on);
        self.on = on;
    }
}

/// When to open the device again.
struct Watch {
    calls: u64,
    heard: Instant,
    /// It has asked for sound since it was opened.
    alive: bool,
    wait: Duration,
}

impl Watch {
    fn new(now: Instant) -> Self {
        Self { calls: 0, heard: now, alive: false, wait: LOST }
    }

    /// It was opened, or that failed.
    fn opened(&mut self, now: Instant) {
        if !std::mem::take(&mut self.alive) {
            self.wait = (self.wait * 2).min(LONGEST);
        }
        self.heard = now;
    }

    /// Whether it is time to open it again.
    fn look(&mut self, now: Instant, calls: u64, broken: bool) -> bool {
        if calls != self.calls {
            *self = Self { calls, heard: now, alive: true, wait: LOST };
        }
        now - self.heard >= if broken && self.alive { BROKEN } else { self.wait }
    }
}

/// The device, on a thread of its own: opening and closing one takes up to a tenth of a second, and
/// longer when something is wrong with it.
struct Output {
    /// Only one thread at a time wants this: the device's, or the one that sets its rate.
    mixer: Arc<Mutex<Mixer>>,
    stats: Arc<Stats>,
    shared: Arc<Shared>,
    tell: Sender<Tell>,
    stream: Option<cpal::Stream>,
    broken: Arc<AtomicBool>,
    ears: Ears,
}

impl Output {
    fn run(mut self, told: &Receiver<Tell>) {
        self.open();
        let mut watch = Watch::new(Instant::now());
        let mut away = false;
        loop {
            match told.recv_timeout(LOOK) {
                Ok(Tell::Leave) => {
                    away = true;
                    self.stream.iter().for_each(|stream| drop(stream.pause()));
                }
                Ok(Tell::Back) => {
                    away = false;
                    // Headphones that went meanwhile were not pulled out of a game that played.
                    self.ears.on = false;
                    session::activate();
                    if self.stream.as_ref().is_none_or(|stream| stream.play().is_err()) {
                        self.open();
                    }
                    watch = Watch { calls: watch.calls, ..Watch::new(Instant::now()) };
                }
                Ok(Tell::Aloud) => self.ears.pulled = false,
                Ok(Tell::Look) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Tell::End) | Err(RecvTimeoutError::Disconnected) => return,
            }
            if away {
                continue;
            }
            self.look();
            if watch.look(Instant::now(), self.stats.calls.load(Relaxed), self.broken.load(Relaxed)) {
                self.open();
                watch.opened(Instant::now());
            }
        }
    }

    fn look(&mut self) {
        let (headphones, other_music) = session::look();
        self.ears.look(headphones);
        self.stats.hushed.store(self.ears.pulled || session::silenced(), Relaxed);
        self.shared.pulled.store(self.ears.pulled, Relaxed);
        self.shared.other_music.store(other_music, Relaxed);
    }

    fn open(&mut self) {
        // The old one first: two would fight for the mixer.
        self.stream = None;
        self.broken.store(false, Relaxed);
        session::activate();
        self.look();
        match self.stream() {
            Ok(stream) => self.stream = Some(stream),
            Err(e) => log::warn!("sound: no device: {e}"),
        }
    }

    fn stream(&self) -> Result<cpal::Stream, cpal::Error> {
        let none = || cpal::Error::new(ErrorKind::DeviceNotAvailable);
        let device = cpal::default_host().default_output_device().ok_or_else(none)?;
        let config = device.default_output_config()?.config();
        let channels = usize::from(config.channels);
        self.mixer.lock().unwrap_or_else(|e| e.into_inner()).set_rate(config.sample_rate);
        let mixer = self.mixer.clone();
        let (broken, stats, tell) = (self.broken.clone(), self.stats.clone(), self.tell.clone());
        let stream = device.build_output_stream(
            config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| match mixer.try_lock() {
                Ok(mut mixer) => mixer.render(out, channels),
                Err(_) => out.fill(0.0),
            },
            move |e: cpal::Error| {
                log::warn!("sound: {e}");
                let lost = matches!(e.kind(), ErrorKind::StreamInvalidated | ErrorKind::DeviceNotAvailable);
                broken.fetch_or(lost, Relaxed);
                if lost || e.kind() == ErrorKind::DeviceChanged {
                    // Perhaps the headphones: not a word through the speaker until somebody has looked.
                    stats.hushed.store(true, Relaxed);
                    let _ = tell.send(Tell::Look);
                }
            },
            None,
        )?;
        stream.play()?;
        Ok(stream)
    }
}

#[cfg(target_os = "ios")]
mod session {
    use objc2::rc::autoreleasepool;
    use objc2_avf_audio::{
        AVAudioSession, AVAudioSessionCategoryAmbient, AVAudioSessionPortBuiltInReceiver,
        AVAudioSessionPortBuiltInSpeaker,
    };

    pub fn activate() {
        // SAFETY: plain calls on the app's one session object, which any thread may make.
        unsafe {
            let session = AVAudioSession::sharedInstance();
            let Some(ambient) = AVAudioSessionCategoryAmbient else { return };
            // Setting what is set already would announce a change, and the stream would be made anew.
            if !session.category().isEqualToString(ambient)
                && let Err(e) = session.setCategory_error(ambient)
            {
                log::warn!("sound: {e}");
            }
            // Fails during a call; the watch tries again.
            let _ = session.setActive_error(true);
        }
    }

    /// Whether there are headphones, and whether another app plays music. The thread has no pool of its
    /// own, and what these calls leave behind would pile up.
    pub fn look() -> (Option<bool>, bool) {
        autoreleasepool(|_| (headphones(), other_music()))
    }

    fn other_music() -> bool {
        // SAFETY: as above.
        unsafe { AVAudioSession::sharedInstance().secondaryAudioShouldBeSilencedHint() }
    }

    /// The system itself stops the stream for a call.
    pub fn silenced() -> bool {
        false
    }

    /// Whether it is heard anywhere but in the phone's own speakers. Without any way out, as in a call,
    /// nobody can tell.
    fn headphones() -> Option<bool> {
        // SAFETY: as above; the description of the route is a copy nobody else has.
        unsafe {
            let own = [AVAudioSessionPortBuiltInSpeaker, AVAudioSessionPortBuiltInReceiver];
            let ways = AVAudioSession::sharedInstance().currentRoute().outputs();
            let other = |i| {
                let port = ways.objectAtIndex(i).portType();
                !own.iter().flatten().any(|own| port.isEqualToString(own))
            };
            (ways.count() > 0).then(|| (0..ways.count()).any(other))
        }
    }
}

/// The app's shell deals with the system's sound focus and says here what came of it: other sounds
/// on the phone decide whether the game's music plays (`other_music`) or nothing of it (`silenced`).
#[cfg(target_os = "android")]
pub fn set_focus(other_music: bool, silenced: bool) {
    session::OTHER_MUSIC.store(other_music, Relaxed);
    session::SILENCED.store(silenced, Relaxed);
}

/// (R) Nobody has run the app there yet.
#[cfg(target_os = "android")]
mod session {
    use super::{AtomicBool, Relaxed};
    use cpal::{
        DeviceType, InterfaceType,
        traits::{DeviceTrait, HostTrait},
    };

    pub static OTHER_MUSIC: AtomicBool = AtomicBool::new(false);
    pub static SILENCED: AtomicBool = AtomicBool::new(false);

    pub fn activate() {}

    /// A call, an alarm or a navigator's voice has the speaker.
    pub fn silenced() -> bool {
        SILENCED.load(Relaxed)
    }

    pub fn look() -> (Option<bool>, bool) {
        let on = |device: cpal::Device| {
            let Ok(about) = device.description() else { return false };
            match about.device_type() {
                DeviceType::Headphones | DeviceType::Headset | DeviceType::HearingAid => true,
                // Ordinary Bluetooth headphones do not say what they are.
                kind => kind != DeviceType::Speaker && about.interface_type() == InterfaceType::Bluetooth,
            }
        };
        (cpal::default_host().output_devices().ok().map(|mut devices| devices.any(on)), OTHER_MUSIC.load(Relaxed))
    }
}

/// On a computer the sound goes on through the speaker, as other games' does.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod session {
    pub fn activate() {}

    pub fn silenced() -> bool {
        false
    }

    pub fn look() -> (Option<bool>, bool) {
        (None, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulled_headphones_silence_the_game_until_they_are_back() {
        let mut ears = Ears::default();
        let mut pulled = |on| {
            ears.look(on);
            ears.pulled
        };
        assert_eq!([Some(false), Some(true), None, Some(false), Some(false)].map(&mut pulled), [false, false, false, true, true]);
        assert_eq!([Some(true), Some(false)].map(&mut pulled), [false, true]);
    }

    #[test]
    fn a_silent_device_is_tried_again_less_and_less_often() {
        let start = Instant::now();
        let mut watch = Watch::new(start);
        let mut tries = Vec::new();
        for second in 1..20 {
            let now = start + Duration::from_secs(second);
            if watch.look(now, 0, false) {
                watch.opened(now);
                tries.push(second);
            }
        }
        assert_eq!(tries, [2, 6, 11, 16]);
        assert!(!watch.look(start + Duration::from_secs(20), 1, true), "it is back");
        assert!(watch.look(start + Duration::from_secs(21), 1, true), "and gone again, and said so");
    }
}
