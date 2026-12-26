//! Hears the game without a speaker. The client folder comes first, then what to do:
//!   walk <out.wav>       a scripted walk through Snowhill, written to a file and measured
//!   play <out.wav> <seconds> <sound number or name>...   some sounds, a second apart
//!   check [part/parts]   decode every sound file of the packs from start to end
//!   list                 which file each sound number, actor and effect needs, one per line
//!   device <seconds>     run the real output, muted: only silence reaches the speaker
use fr_assets::Packs;
use fr_sound::{ActorSounds, At, Audio, Feeder, Listener, Mixer, Out, Recording, Sounds, decode::Decoder};
use std::{path::Path, sync::Arc, time::Instant};

const RATE: u32 = Recording::RATE;
/// Frames of the picture per second.
const FPS: usize = 60;
const NORTH: [f32; 3] = [1.0, 0.0, 0.0];

type Try<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Try<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let [client, rest @ ..] = &args[..] else { return Err("which client folder?".into()) };
    let packs = Arc::new(Packs::open(Path::new(client))?);
    match rest {
        ["walk", out] => walk(packs, out),
        ["play", out, seconds, sounds @ ..] => play(packs, out, seconds.parse()?, sounds),
        ["check", part @ ..] => check(&packs, part.first().copied().unwrap_or("0/1")),
        ["list"] => list(&packs),
        ["device", seconds] => device(packs, seconds.parse()?),
        _ => Err("walk, play, check, list or device?".into()),
    }
}

/// The three threads one after the other, as fast as they can.
struct Studio {
    sounds: Sounds,
    mixer: Mixer,
    feeder: Feeder,
    heard: Vec<f32>,
    hour: f32,
    busy: f64,
    most: u32,
}

impl Studio {
    fn new(packs: Arc<Packs>) -> Self {
        let start = Instant::now();
        let (sounds, mut mixer, feeder) = Sounds::new(packs, 7);
        eprintln!("tables read in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
        mixer.set_rate(RATE);
        Self { sounds, mixer, feeder, heard: Vec::new(), hour: 12.0, busy: 0.0, most: 0 }
    }

    fn time(&self) -> f32 {
        self.heard.len() as f32 / 2.0 / RATE as f32
    }

    fn frame(&mut self, position: [f32; 3]) {
        let start = Instant::now();
        self.sounds.update(1.0 / FPS as f32, Listener { position, right: NORTH }, self.hour);
        self.feeder.pump();
        let from = self.heard.len();
        self.heard.resize(from + 2 * RATE as usize / FPS, 0.0);
        self.mixer.render(&mut self.heard[from..], 2);
        self.busy += start.elapsed().as_secs_f64();
        self.most = self.most.max(self.sounds.stats().voices());
    }

    fn finish(self, path: &str) -> Try<()> {
        let seconds = self.time();
        measure(&self.heard);
        println!(
            "{seconds:.1} s, late frames {}, most voices {}, all three threads {:.2}% of one core",
            self.sounds.stats().late(),
            self.most,
            self.busy / f64::from(seconds) * 100.0
        );
        Ok(Recording::create(Path::new(path))?.write(&self.heard)?)
    }
}

/// Level, clipping, clicks and holes, in numbers.
fn measure(heard: &[f32]) {
    let peak = heard.iter().fold(0.0f32, |most, s| most.max(s.abs()));
    let rms = |part: &[f32]| (part.iter().map(|s| f64::from(s * s)).sum::<f64>() / part.len().max(1) as f64).sqrt();
    let clipped = heard.iter().filter(|s| s.abs() >= 0.999).count();
    let bad = heard.iter().filter(|s| !s.is_finite()).count();
    let db = |x: f64| 20.0 * x.max(1e-9).log10();
    println!("peak {peak:.3}, level {:.1} dB, clipped samples {clipped}, not a number {bad}", db(rms(heard)));
    // 20 ms of nothing at all, with sound before and after it.
    let pieces: Vec<bool> = heard.chunks(RATE as usize / 25).map(|p| p.iter().all(|s| s.abs() < 1e-5)).collect();
    let first = pieces.iter().position(|silent| !silent).unwrap_or(0);
    let last = pieces.iter().rposition(|silent| !silent).unwrap_or(0);
    let holes = pieces[first..=last.min(pieces.len().saturating_sub(1))].iter().filter(|silent| **silent).count();
    println!("sound from {:.2} s to {:.2} s, silent 20 ms pieces between {holes}", first as f32 * 0.02, last as f32 * 0.02);
}

fn walk(packs: Arc<Packs>, out: &str) -> Try<()> {
    let boots = Arc::new(ActorSounds::parse(&packs.read("human_m.adr")?)?);
    let fire = Arc::new(ActorSounds::parse(&packs.read("gw_brazier_01.adr")?)?);
    let mut studio = Studio::new(packs);
    studio.sounds.enter_zone("FabledRealms", "sky_snowhill24");
    studio.sounds.arrive();
    let mut before = None;
    // Out of Snowhill, past a fire, a fight, night falls, and away to another place.
    let (from, to) = ([156.0, 28.0, 390.0], [276.0, 28.0, 390.0]);
    for frame in 0..90 * FPS {
        let t = frame as f32 / FPS as f32;
        let along = (t / 30.0).min(1.0);
        let mut place: [f32; 3] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * along);
        if t >= 70.0 {
            place = [460.0, 66.0, 284.0];
        }
        studio.hour = if t < 50.0 { 12.0 } else { 23.0 };
        studio.sounds.set_combat((35.0..45.0).contains(&t));
        let slot = if t < 30.0 { "loc_run" } else { "loc_stand" };
        studio.sounds.actor(1, &boots, place, slot, t % 0.6);
        studio.sounds.actor(2, &fire, [216.0, 28.0, 396.0], "", 0.0);
        if frame == 48 * FPS {
            studio.sounds.play_named("UI_ButtonPress", At::Everywhere);
        }
        studio.frame(place);
        let (areas, ambience, music) = studio.sounds.place();
        let now = (areas.join(", "), ambience, music);
        if before.as_ref() != Some(&now) {
            println!("{t:6.2} s  ambience {:?}  music {:?}  in {}", now.1, now.2, now.0);
            before = Some(now);
        }
    }
    studio.finish(out)
}

fn play(packs: Arc<Packs>, out: &str, seconds: f32, sounds: &[&str]) -> Try<()> {
    let mut studio = Studio::new(packs);
    for frame in 0..(seconds * FPS as f32) as usize {
        if let Some(sound) = (frame % FPS == 0).then(|| sounds.get(frame / FPS)).flatten() {
            let at = At::Point([2.0, 0.0, 0.0]);
            let started = match sound.parse() {
                Ok(id) => studio.sounds.play(id, at),
                Err(_) => studio.sounds.play_named(sound, at),
            };
            println!("{sound}: {}", if started.is_some() { "plays" } else { "nothing to hear" });
        }
        studio.frame([0.0; 3]);
    }
    studio.finish(out)
}

fn is_sound(name: &str) -> bool {
    [".mp3", ".ogg", ".wav"].iter().any(|end| name.ends_with(end))
}

fn check(packs: &Arc<Packs>, part: &str) -> Try<()> {
    let (part, parts) = part.split_once('/').ok_or("part/parts")?;
    let (part, parts): (usize, usize) = (part.parse()?, part_count(parts)?);
    let mut names: Vec<_> = packs.names().filter(|name| is_sound(name)).collect();
    names.sort_unstable();
    let (mut good, mut seconds, start) = (0, 0.0, Instant::now());
    for name in names.iter().skip(part).step_by(parts) {
        match Decoder::open(packs, name) {
            Ok(mut decoder) => {
                let mut frames = 0;
                while let Some(piece) = decoder.next() {
                    frames += piece.len();
                }
                if frames == 0 {
                    println!("{name}: no sound in it");
                } else {
                    good += 1;
                    let length = frames as f64 / f64::from(decoder.rate);
                    seconds += length;
                    println!("ok\t{name}\t{length:.3}");
                }
            }
            Err(e) => println!("{name}: {e:?}"),
        }
    }
    let speed = seconds / start.elapsed().as_secs_f64();
    println!("{good} good, {:.1} hours, decoded {speed:.0} times as fast as it plays", seconds / 3600.0);
    Ok(())
}

fn part_count(text: &str) -> Try<usize> {
    Ok(text.parse::<usize>()?.max(1))
}

fn list(packs: &Arc<Packs>) -> Try<()> {
    let tables = fr_sound::tables::Tables::load(packs);
    for (id, sound) in &tables.sounds {
        for file in &sound.files {
            println!("sound\t{id}\t{}\t{}\t{}", sound.category, sound.name, file.name.to_lowercase());
        }
    }
    for (id, effect) in &tables.effects {
        effect.cues.iter().for_each(|cue| println!("effect\t{id}\t{}", cue.sound));
    }
    for name in packs.names() {
        if let Some(zone) = name.strip_suffix("areas.xml") {
            for area in fr_sound::tables::parse_areas(&String::from_utf8_lossy(&packs.read(name)?)) {
                area.beds.iter().for_each(|(track, id, _)| println!("area\t{zone}\t{track:?}\t{id}"));
                area.combat.iter().for_each(|id| println!("area\t{zone}\tCombat\t{id}"));
                let strays = area.strays.iter().map(|s| s.effect);
                let effects = strays.chain(area.effects.iter().map(|e| e.0));
                effects.for_each(|id| println!("area\t{zone}\tEffect\t{id}"));
            }
        } else if name.ends_with(".adr") {
            let Ok(actor) = ActorSounds::parse(&packs.read(name)?) else {
                println!("damaged\t{name}");
                continue;
            };
            actor.always.iter().for_each(|id| println!("actor\t{name}\tSound({id})"));
            let moments = actor.animations.values().flatten();
            moments.for_each(|moment| println!("actor\t{name}\t{:?}", moment.what));
            for file in actor.own.values().flat_map(|sound| &sound.files) {
                println!("own\t{name}\t{}", file.name.to_lowercase());
            }
        }
    }
    Ok(())
}

fn device(packs: Arc<Packs>, seconds: f32) -> Try<()> {
    let mut audio = Audio::start(packs, &Out::Device);
    audio.mute(true);
    audio.sounds.enter_zone("FabledRealms", "sky_snowhill24");
    audio.sounds.arrive();
    let listener = Listener { position: [156.0, 28.0, 390.0], right: NORTH };
    let frames = (seconds * FPS as f32) as usize;
    for frame in 0..frames {
        // Away for a second in the middle.
        if frame == frames / 2 {
            audio.leave();
            std::thread::sleep(std::time::Duration::from_secs(1));
            println!("left and came back");
            audio.resume();
        }
        audio.update(1.0 / FPS as f32, listener, 12.0);
        if frame % FPS == 0 {
            let stats = audio.sounds.stats();
            println!("running {}, voices {}, late frames {}", audio.is_running(), stats.voices(), stats.late());
        }
        std::thread::sleep(std::time::Duration::from_secs_f32(1.0 / FPS as f32));
    }
    Ok(())
}
