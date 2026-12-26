//! Plays made-up packs without a device and looks at the samples.
use fr_assets::{Packs, write_pack};
use fr_sound::{ActorSounds, At, Feeder, Listener, Mixer, Sounds};
use std::{f32::consts::TAU, path::PathBuf, sync::Arc};

const RATE: usize = 48_000;
const HERE: [f32; 3] = [0.0; 3];

const SOUNDS: &str = r#"<Definitions>
    <EffectDefinition name="Hum" id="1" controlType="2" playbackType="1" category="3" loopCount="0"
        attenuationDistance="2" clipDistance="20"><SoundDefinition fileName="hum.wav" weight="1"/></EffectDefinition>
    <EffectDefinition name="Step &lt;1&gt;" id="2" controlType="2" playbackType="1" category="3" loopCount="1"
        attenuationDistance="2" clipDistance="20"><SoundDefinition fileName="step.wav"/></EffectDefinition>
    <EffectDefinition name="Birds" id="3" controlType="1" category="2" loopCount="0" startTimeOfDay="-5"
        stopTimeOfDay="-3"><SoundDefinition fileName="hum.wav"/></EffectDefinition>
    <EffectDefinition name="Owls" id="4" controlType="1" category="2" loopCount="0" startTimeOfDay="-3"
        stopTimeOfDay="-5"><SoundDefinition fileName="hum.wav"/></EffectDefinition>
    <EffectDefinition name="Tune" id="5" controlType="1" category="1" loopCount="1">
        <SoundDefinition fileName="step.wav"/></EffectDefinition>
    <EffectDefinition name="Broken" id="6" controlType="1" playbackType="3" category="3" loopCount="0">
        <SoundDefinition fileName="broken.mp3"/><SoundDefinition fileName="hole.ogg"/></EffectDefinition>
    <EffectDefinition name="Gone" id="7" controlType="1" loopCount="0"><SoundDefinition fileName="no.mp3"/></EffectDefinition>
    <EffectDefinition name="Speck" id="8" controlType="1" loopCount="0"><SoundDefinition fileName="speck.wav"/></EffectDefinition>
</Definitions>"#;

const AREAS: &str = r#"
    <AreaDefinition name="Wood" id="1" shape="sphere" x1="0" y1="0" z1="0" radius="-50">
        <Property type="Sound(Background)" TrackId="1" SoundDefinitionId="3" FinishPlaying="1"/>
        <Property type="Sound(Background)" TrackId="1" SoundDefinitionId="4" FinishPlaying="1"/>
        <Property type="Music(Background)" TrackId="2" SoundDefinitionId="5" FinishPlaying="1"/>
        <Property type="CombatMusic" SoundDefinitionId="1"/>
    </AreaDefinition>
    <AreaDefinition name="Off" id="2" AreaEnabled="0" shape="sphere" x1="0" y1="0" z1="0" radius="9">
        <Property type="Sound(Background)" TrackId="1" SoundDefinitionId="1"/>
    </AreaDefinition>"#;

const EFFECTS: &str = r#"<Definitions><EffectDefinition name="Blow" id="9">
    <Effect effectType="PARTICLE" effectId="2"><Trigger time="0" eventSlot="0"/></Effect>
    <Effect effectType="SOUND" effectId="1"><Trigger time="0.1" eventSlot="0"/><Trigger time="0.5" eventSlot="1"/></Effect>
</EffectDefinition></Definitions>"#;

/// A tone of `cycles` whole waves, so that its end fits its beginning.
fn tone(seconds: f32, cycles: f32) -> Vec<u8> {
    let frames = (seconds * RATE as f32) as u32;
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wav[4..8].copy_from_slice(&(36 + frames * 2).to_le_bytes());
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend((frames * 2).to_le_bytes());
    let wave = |i: u32| (i as f32 / frames as f32 * cycles * TAU).sin();
    wav.extend((0..frames).flat_map(|i| ((wave(i) * 16_000.0) as i16).to_le_bytes()));
    wav
}

struct Room {
    folder: PathBuf,
    sounds: Sounds,
    mixer: Mixer,
    feeder: Feeder,
    ears: [f32; 3],
    hour: f32,
}

impl Room {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("fr-sound-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Resources")).unwrap();
        std::fs::write(folder.join("Resources/ActorCompositeEffectDefinitions.xml"), EFFECTS).unwrap();
        std::fs::create_dir_all(folder.join("Resources/SKY")).unwrap();
        std::fs::write(folder.join("Resources/SKY/cave.xml"), r#"<Sky><Night StartTime="00:00"/></Sky>"#).unwrap();
        let files = [
            ("ActorSoundEmitterDefinitions.xml", SOUNDS.into()),
            ("WoodAreas.xml", AREAS.into()),
            ("hum.wav", tone(0.1, 44.0)),
            ("speck.wav", tone(0.0001, 1.0)),
            ("step.wav", tone(0.2, 88.0)),
            ("broken.mp3", (0..9000u32).map(|i| (i * i % 251) as u8).collect()),
            ("hole.ogg", vec![0; 9000]),
        ];
        write_pack(&folder.join("Assets_000.pack"), &files.map(|(name, bytes)| (name.into(), bytes))).unwrap();
        let (sounds, mut mixer, feeder) = Sounds::new(Arc::new(Packs::open(&folder).unwrap()), 1);
        mixer.set_rate(RATE as u32);
        Self { folder, sounds, mixer, feeder, ears: HERE, hour: 12.0 }
    }

    fn hear(&mut self, seconds: f32) -> Vec<[f32; 2]> {
        let mut heard = Vec::new();
        for _ in 0..(seconds * 60.0).round() as usize {
            heard.extend(self.frame());
        }
        heard
    }

    fn frame(&mut self) -> Vec<[f32; 2]> {
        let listener = Listener { position: self.ears, right: [1.0, 0.0, 0.0] };
        self.sounds.update(1.0 / 60.0, listener, self.hour);
        self.feeder.pump();
        let mut out = vec![0.0; RATE / 60 * 2];
        self.mixer.render(&mut out, 2);
        out.chunks(2).map(|f| [f[0], f[1]]).collect()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn peak(heard: &[[f32; 2]], side: usize) -> f32 {
    heard.iter().fold(0.0, |most, frame| most.max(frame[side].abs()))
}

#[test]
fn a_loop_has_no_seam_and_ends_without_a_click() {
    let mut room = Room::new("seam");
    let hum = room.sounds.play(1, At::Point([0.0, 0.0, 1.0])).unwrap();
    let mut heard = room.hear(2.0);
    // 440 Hz at this level changes this much from one sample to the next, and never more.
    let steepest = 16_000.0 / 32_768.0 * TAU * 440.0 / RATE as f32 * 1.05;
    let steps = |heard: &[[f32; 2]]| heard.windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f32::max);
    assert!((peak(&heard, 0) - 0.488).abs() < 0.01, "{}", peak(&heard, 0));
    assert!(heard[4800..].chunks(480).all(|part| peak(part, 0) > 0.4), "a hole");
    room.sounds.stop(hum);
    heard.extend(room.hear(0.5));
    assert!(steps(&heard) <= steepest, "a click of {}", steps(&heard));
    assert_eq!(peak(&heard[heard.len() - 100..], 0), 0.0);
    assert_eq!((room.sounds.stats().late(), room.sounds.stats().voices()), (0, 0));
}

#[test]
fn distance_and_side_are_heard_and_far_loops_come_back() {
    let mut room = Room::new("distance");
    let hum = room.sounds.play(1, At::Point([4.0, 0.0, 0.0])).unwrap();
    let right = room.hear(0.5);
    // Twice the near distance, half the level; the left ear is turned away.
    assert!((peak(&right, 1) - 0.244).abs() < 0.01 && peak(&right, 0) < 0.1);
    assert!(room.sounds.play(2, At::Point([30.0, 0.0, 0.0])).is_none(), "too far to begin");
    room.ears = [100.0, 0.0, 0.0];
    room.hear(0.5);
    assert_eq!((room.sounds.stats().voices(), room.sounds.is_playing(hum)), (0, true));
    room.ears = [8.0, 0.0, 0.0];
    let left = room.hear(0.5);
    assert!(peak(&left, 0) > 0.2 && peak(&left, 1) < 0.1);
}

#[test]
fn a_crowd_stays_within_the_voices_and_does_not_clip() {
    let mut room = Room::new("crowd");
    let crowd: Vec<_> =
        (0..100).filter_map(|i| room.sounds.play(1, At::Point([0.0, 0.0, 2.0 + i as f32 * 0.1]))).collect();
    assert_eq!(crowd.len(), 100);
    let heard = room.hear(1.0);
    assert!(peak(&heard, 0) <= 0.9501, "{}", peak(&heard, 0));
    assert_eq!(room.sounds.stats().voices(), 32);
    let steps = (0..20).filter(|_| room.sounds.play(2, At::Point(HERE)).is_some()).count();
    assert_eq!(steps, 6, "the same short sound over and over");
    room.hear(0.1);
    assert!(room.sounds.stats().voices() <= 48);
    crowd.into_iter().for_each(|handle| room.sounds.stop(handle));
    room.hear(0.6);
    assert_eq!(room.sounds.stats().voices(), 0);
}

#[test]
fn a_place_changes_with_the_hour_the_fight_and_the_way_out() {
    let mut room = Room::new("place");
    room.sounds.enter_zone("Wood", "none");
    room.hear(0.5);
    assert_eq!(room.sounds.place(), (vec![], None, None), "nobody knows yet where the player is");
    room.sounds.arrive();
    room.hear(0.1);
    assert_eq!(room.sounds.place(), (vec!["Wood"], Some(3), Some(5)));
    // The tune plays once for each visit.
    room.hear(1.0);
    assert_eq!(room.sounds.place().2, None);
    room.hour = 23.0;
    room.sounds.set_combat(true);
    room.hear(0.5);
    assert_eq!(room.sounds.place(), (vec!["Wood"], Some(4), Some(1)));
    // At the edge of a fight it goes on and off, and its tune plays on.
    for frame in 0..180 {
        room.sounds.set_combat(frame / 30 % 2 == 1);
        room.frame();
        assert_eq!(room.sounds.place().2, Some(1), "frame {frame}");
    }
    room.sounds.set_combat(false);
    room.hear(room.sounds.combat_hold + 0.5);
    assert_eq!(room.sounds.place().2, None);
    room.ears = [90.0, 0.0, 0.0];
    room.hear(0.5);
    assert_eq!(room.sounds.place(), (vec![], None, None));
    room.ears = HERE;
    room.hear(0.3);
    assert_eq!(room.sounds.place().2, Some(5));
}

#[test]
fn what_a_feature_started_ends_with_the_place() {
    let mut room = Room::new("features");
    room.sounds.enter_zone("Wood", "none");
    room.sounds.arrive();
    let loops = [At::Everywhere, At::Point(HERE)].map(|at| room.sounds.play(1, at).unwrap());
    let effect = room.sounds.effect(9, At::Point(HERE)).unwrap();
    room.hear(0.3);
    let click = room.sounds.play(2, At::Everywhere).unwrap();
    room.sounds.enter_zone("Wood", "none");
    room.hear(0.1);
    assert!(loops.iter().chain([&effect]).all(|handle| !room.sounds.is_playing(*handle)));
    assert!(room.sounds.is_playing(click), "what is short rings out");
    assert_eq!(room.sounds.place().1, Some(3), "the ambience goes on");
    // The server is gone, and the place is still there.
    let hum = room.sounds.play(1, At::Everywhere).unwrap();
    room.sounds.leave_place();
    room.hear(0.5);
    assert_eq!((room.sounds.is_playing(hum), room.sounds.stats().voices()), (false, 1));
}

#[test]
fn sounds_of_a_time_without_output_are_not_made_up_for() {
    let mut room = Room::new("late");
    let hum = room.sounds.play(1, At::Point(HERE)).unwrap();
    room.hear(0.1);
    for _ in 0..600 {
        room.sounds.play(2, At::Point(HERE));
        room.sounds.update(1.0 / 60.0, Listener { position: HERE, right: [1.0, 0.0, 0.0] }, 12.0);
    }
    room.hear(0.1);
    assert_eq!((room.sounds.stats().voices(), room.sounds.is_playing(hum)), (1, true));
}

#[test]
fn an_instance_has_the_hours_of_its_own_sky() {
    let mut room = Room::new("cave");
    room.sounds.enter_zone("Wood", "cave.xml");
    room.sounds.arrive();
    room.hear(0.1);
    assert_eq!(room.sounds.place().1, Some(4), "it is always night there");
}

#[test]
fn entering_the_same_zone_again_doubles_nothing() {
    let mut room = Room::new("again");
    let mut swimmer = ActorSounds::parse(&walker()).unwrap();
    swimmer.always.push(1);
    let swimmer = Arc::new(swimmer);
    for frame in 0..120 {
        if frame % 30 == 0 {
            room.sounds.enter_zone("Wood", "none");
        }
        // The app names the same actor again before the sounds have their turn.
        room.sounds.actor(7, &swimmer, HERE, "loc_swim", frame as f32 / 60.0 % 0.5);
        room.frame();
    }
    assert_eq!(room.sounds.stats().voices(), 2, "one that always sounds, and one of the clip");
}

fn record(kind: u8, value: &[u8]) -> Vec<u8> {
    [&[kind, value.len() as u8], value].concat()
}

/// Always hums; a step at 0.1 s of a clip and one at its start; an own loop while it swims.
fn walker() -> Vec<u8> {
    let trigger = |id: u8, time: f32| {
        record(1, &[record(2, &[1]), record(5, &[id]), record(1, &record(1, &time.to_be_bytes()))].concat())
    };
    let slot = |name: &[u8], triggers: &[Vec<u8>]| record(1, &[record(2, name), triggers.concat()].concat());
    let file = record(1, &record(1, b"hum.wav\0"));
    let own = [file, record(2, &[200]), record(18, &[0]), record(14, &[8])].concat();
    let slots = [slot(b"loc_run\0", &[trigger(2, 0.1), trigger(2, 0.0)]), slot(b"Loc_Swim\0", &[trigger(200, 0.0)])];
    [record(3, &record(1, &record(1, &own))), record(10, &slots.concat())].concat()
}

#[test]
fn an_animation_makes_its_sounds_and_ends_its_loops() {
    let mut room = Room::new("walker");
    let walker = Arc::new(ActorSounds::parse(&walker()).unwrap());
    let mut begun = 0;
    let mut before = 0;
    for frame in 0..120 {
        room.sounds.actor(7, &walker, HERE, "loc_run", frame as f32 / 60.0 % 0.5);
        room.frame();
        let now = room.sounds.stats().voices();
        begun += now.saturating_sub(before);
        before = now;
    }
    // Four rounds of the clip with two steps each.
    assert_eq!(begun, 8);
    for frame in 0..120 {
        room.sounds.actor(7, &walker, HERE, "loc_swim", frame as f32 / 60.0 % 0.5);
        room.frame();
    }
    assert_eq!(room.sounds.stats().voices(), 1, "one loop, however often its clip comes round");
    let humming = Arc::new(ActorSounds { always: vec![1, 1], ..Default::default() });
    for (body, voices) in [(&humming, 2), (&Arc::default(), 0)] {
        for _ in 0..30 {
            room.sounds.actor(7, body, HERE, "loc_swim", 0.0);
            room.frame();
        }
        assert_eq!(room.sounds.stats().voices(), voices, "another shape, other sounds");
    }
    room.sounds.actor(7, &humming, HERE, "", 0.0);
    room.hear(1.0);
    assert_eq!(room.sounds.stats().voices(), 0, "nobody mentions the actor any more");
}

#[test]
fn an_effect_starts_and_ends_its_sounds() {
    let mut room = Room::new("effect");
    assert!(room.sounds.effect(9, At::Point(HERE)).is_some() && room.sounds.effect(8, At::Everywhere).is_none());
    let heard = room.hear(1.0);
    let at = |seconds: f32| peak(&heard[(seconds * RATE as f32) as usize..][..480], 0);
    assert_eq!((at(0.02) > 0.1, at(0.3) > 0.1, at(0.7) > 0.1), (false, true, false));
}

#[test]
fn missing_and_damaged_files_are_silence() {
    let mut room = Room::new("damage");
    assert!(room.sounds.play(7, At::Everywhere).is_none() && room.sounds.play(70, At::Everywhere).is_none());
    assert!(room.sounds.play_named("step <1>", At::Point(HERE)).is_some());
    for (id, why) in [(6, "a list without a good file ends"), (8, "a loop of almost nothing ends")] {
        let broken = room.sounds.play(id, At::Everywhere).unwrap();
        room.hear(0.5);
        assert!(!room.sounds.is_playing(broken), "{why}");
    }
    let actor = walker();
    for length in 0..actor.len() {
        let _ = ActorSounds::parse(&actor[..length]);
    }
}
