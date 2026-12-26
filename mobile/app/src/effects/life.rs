//! Where a particle is and how it looks at a moment. Nothing is stored for a particle: all of it
//! follows from its number, its birth and the client's file, so thousands cost no memory and an
//! effect that was out of sight is right when it comes back.
use fr_assets::effects::{Beam, Controller, Curve, Emitter, Instance, Particles, Phase, Shape};
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::TAU;

/// Random numbers, the same ones again for the same particle.
#[derive(Clone, Copy)]
pub struct Dice(u32);

impl Dice {
    pub fn new(seed: u32, slot: u32, turn: u32) -> Self {
        let mix = |a: u32, b: u32| (a ^ b).wrapping_mul(0x9e37_79b1).rotate_left(13);
        let state = mix(mix(mix(0x5bd1_e995, seed), slot), turn);
        Self(state ^ state >> 15)
    }

    /// From 0 to 1.
    pub fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut z = self.0;
        z = (z ^ z >> 15).wrapping_mul(z | 1);
        z ^= z.wrapping_add((z ^ z >> 7).wrapping_mul(z | 61));
        ((z ^ z >> 14) >> 8) as f32 / (1 << 24) as f32
    }

    fn between(&mut self, [low, high]: [f32; 2]) -> f32 {
        low + (high - low) * self.roll()
    }

    /// A direction, every one as likely.
    fn way(&mut self) -> Vec3 {
        let z = self.roll() * 2.0 - 1.0;
        let (sin, cos) = (self.roll() * TAU).sin_cos();
        let flat = (1.0 - z * z).max(0.0).sqrt();
        Vec3::new(cos * flat, sin * flat, z)
    }
}

/// While these seconds of the effect's clock last, an emitter lets particles out. Its own clock, by
/// which each particle has its turn, runs since `origin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub origin: f32,
    pub from: f32,
    pub to: f32,
}

/// How long one particle of an emitter can be seen; a place in the emitter is taken again after it.
pub fn cycle(emitter: &Emitter) -> f32 {
    emitter.life[0].max(emitter.life[1]) * emitter.beam.map_or(1.0, |beam| 1.0 + beam.length)
}

/// When an emitter works, as far as it still shows at `now`. `ended`: the effect was stopped then.
///
/// Client: the emitter's clock begins with its first event and does not wait while it is stopped
/// (`0x00872a8c`, `0x00879f79`). A burst comes once; in a continuous file it begins anew at the first
/// `EndTime` after it is over, whenever its own start is (`0x00868b10`).
pub fn windows(file: &Particles, instance: &Instance, emitter: &Emitter, now: f32, ended: Option<f32>) -> Vec<Window> {
    /// Repeats that can still be seen together.
    const LATEST: f32 = 8.0;
    /// (R) What starts at the very end still lets out the particles of one frame.
    const FRAME: f32 = 1.0 / 30.0;
    let starts = if instance.starts.is_empty() { &[0.0][..] } else { &instance.starts };
    let (cycle, again) = (cycle(emitter), file.continuous && file.end > 0.0);
    let first = instance.stops.first().map_or(starts[0], |stop| stop.min(starts[0]));
    // Open from a start to the next stop, which may be that of the next turn.
    let next = instance.stops.first().filter(|_| again).map_or(f32::INFINITY, |stop| stop + file.end);
    let turn = if again && !instance.stops.is_empty() { (now / file.end).floor() } else { 0.0 };
    let mut open: Vec<(f32, f32)> = Vec::new();
    for turn in ((turn - LATEST).max(0.0) as i32..).take_while(|n| *n as f32 <= turn) {
        let shift = if turn == 0 { 0.0 } else { turn as f32 * file.end };
        for &from in starts {
            let to = instance.stops.iter().copied().find(|&stop| stop > from).unwrap_or(next);
            let to = if again { to } else { to.min(file.end).max(from + FRAME) };
            match open.last_mut() {
                Some(last) if from + shift <= last.1 => last.1 = last.1.max(to + shift),
                _ => open.push((from + shift, to + shift)),
            }
        }
    }
    let mut origins = vec![first];
    if !emitter.continuous && again {
        let (once, every) = (((first + cycle) / file.end).ceil().max(1.0), (cycle / file.end).ceil().max(1.0));
        let last = ((now / file.end - once) / every).floor();
        origins.extend([last - 1.0, last].iter().filter(|n| **n >= 0.0).map(|n| (once + n * every) * file.end));
    }
    let mut windows = Vec::new();
    for origin in origins {
        let done = if emitter.continuous { f32::INFINITY } else { origin + emitter.spread * cycle };
        for &(from, to) in &open {
            let to = to.min(ended.unwrap_or(f32::INFINITY));
            if from <= now && from < to && from <= done && to > origin && to.min(done) + cycle >= now {
                windows.push(Window { origin, from, to });
            }
        }
    }
    windows
}

/// The birth of the particle that has place `slot` now, and which one it is there.
pub fn birth(emitter: &Emitter, window: Window, slot: u32, now: f32) -> Option<(f32, u32)> {
    let period = cycle(emitter);
    let first = window.origin + slot as f32 / emitter.count.max(1) as f32 * emitter.spread * period;
    let mut turn = 0.0;
    if emitter.continuous {
        turn = ((now - first) / period).floor();
        if first + turn * period >= window.to {
            turn = ((window.to - first) / period).ceil() - 1.0;
        }
        turn = turn.max(0.0);
    }
    let born = first + turn * period;
    let out = born >= window.from && born < window.to && (0.0..=period).contains(&(now - born));
    // The clock's own start keeps repeats apart.
    out.then_some((born, turn as u32 ^ window.origin.to_bits()))
}

/// What a particle starts from.
pub struct Source<'a> {
    /// From the emitter's own space into the particle's.
    pub place: Mat4,
    /// Of the whole effect.
    pub scale: f32,
    /// Bones for [`Shape::Skeleton`], from joint to joint in the emitter's space like any other shape
    /// (client `0x0087a090`): the actor's own.
    pub bones: &'a [(Vec3, Vec3)],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    pub position: Vec3,
    pub color: [f32; 4],
    /// Metres from edge to edge.
    pub size: f32,
    /// Radians.
    pub angle: f32,
    pub frame: f32,
}

/// The place and the direction a shape gives, in the emitter's space with +Z along its axis.
/// Client: circle and cylinder `0x008891a0`, line `0x008895d0`, box `0x00889740`, sphere
/// `0x00889c80`, skeleton `0x008898f0`.
fn shape(shape: &Shape, slot: u32, dice: &mut Dice, bones: &[(Vec3, Vec3)]) -> (Vec3, Vec3) {
    let share = |steps: Option<u32>, roll: f32| steps.map_or(roll, |n| (slot % n.max(1)) as f32 / n.max(1) as f32);
    match *shape {
        Shape::Circle { radius, inner, height, launch, steps } => {
            let (sin, cos) = (share(steps, dice.roll()) * TAU).sin_cos();
            let r = (dice.roll() * (radius * radius - inner * inner) + inner * inner).max(0.0).sqrt();
            let up = (dice.roll() - 0.5) * height;
            let (out, along) = launch.sin_cos();
            (Vec3::new(cos * r, sin * r, up), Vec3::new(cos * out, sin * out, along))
        }
        Shape::Sphere { radius, inner } => {
            let way = dice.way();
            let (inner, outer) = (inner.powi(3), radius.powi(3));
            (way * (inner + (outer - inner) * dice.roll()).max(0.0).cbrt(), way)
        }
        Shape::Line { start, end, steps } => {
            (Vec3::from(start).lerp(end.into(), share(steps, dice.roll())), dice.way())
        }
        Shape::Box { min, max } => {
            let at = Vec3::new(dice.roll(), dice.roll(), dice.roll());
            let (min, max) = (Vec3::from(min), Vec3::from(max));
            (min + (max - min) * at, dice.way())
        }
        Shape::Skeleton => {
            let bone = bones.get((dice.roll() * bones.len() as f32) as usize);
            let along = dice.roll();
            (bone.map_or(Vec3::ZERO, |(a, b)| a.lerp(*b, along)), dice.way())
        }
    }
}

fn at<const N: usize>(curve: &Curve<N>, age: f32) -> [f32; N] {
    curve.at(age)
}

/// Client `0x00885e40`.
fn hsv([hue, s, v, a]: [f32; 4]) -> [f32; 4] {
    let h = (hue / 60.0).rem_euclid(6.0);
    let pure = [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (n + h) % 6.0;
        1.0 - k.min(4.0 - k).clamp(0.0, 1.0)
    });
    let [r, g, b] = pure.map(|c| ((1.0 - s) * (1.0 - c) + c) * v);
    [r, g, b, a]
}

fn frame_of(rows: &[[f32; 2]], roll: f32) -> f32 {
    let mut left = roll * rows.iter().map(|[_, weight]| weight).sum::<f32>();
    for [frame, weight] in rows {
        left -= weight;
        if left < 0.0 {
            return *frame;
        }
    }
    rows.last().map_or(0.0, |[frame, _]| *frame)
}

/// The life of one particle in seconds.
pub fn life(emitter: &Emitter, mut dice: Dice) -> f32 {
    dice.between(emitter.life)
}

/// A particle `age` seconds old that lives for `life`. `dice` are its own and fresh.
pub fn look(emitter: &Emitter, source: &Source, slot: u32, mut dice: Dice, life: f32, age: f32) -> Seen {
    let t = (age / life).clamp(0.0, 1.0);
    dice.roll(); // Its life.
    let (from, way) = shape(&emitter.shape, slot, &mut dice, source.bones);
    let way = source.place.transform_vector3(way).normalize_or_zero();
    let mut seen =
        Seen { position: source.place.w_axis.truncate(), color: [1.0; 4], size: 1.0, angle: 0.0, frame: 0.0 };
    let (mut speed, mut pull, mut moves, mut aside) = (Vec3::ZERO, Vec3::ZERO, false, Vec3::ZERO);
    for controller in &emitter.controllers {
        match controller {
            Controller::PositionFromShape { offset } => {
                seen.position = source.place.transform_point3(from) + way * *offset * source.scale;
            }
            // The shape's direction or any (client `0x0088aad0`), bent by the bias, then the speed.
            Controller::VelocityFromShape { bias, speed: range } => {
                speed += (way + Vec3::from(*bias)) * dice.between(*range);
            }
            Controller::RandomVelocity { bias, speed: range } => {
                speed += (dice.way() + Vec3::from(*bias)) * dice.between(*range);
            }
            Controller::ConstantVelocity(velocity) => speed += Vec3::from(*velocity),
            Controller::Acceleration(change) => pull += Vec3::from(*change),
            Controller::ApplyVelocity => moves = true,
            Controller::OffsetCurve(curve) => aside += Vec3::from(at(curve, t)),
            Controller::OffsetWave { amplitude, frequency, phase } => {
                let turned = dice.between(*frequency) * age;
                let phase = match phase {
                    Phase::Offset(phase) => Vec3::from(*phase),
                    Phase::Random(range) => Vec3::new(dice.between(*range), dice.between(*range), dice.between(*range)),
                };
                let wave = (phase + turned).to_array().map(|degrees| degrees.to_radians().sin());
                aside += Vec3::from(at(amplitude, t)) * Vec3::from(wave);
            }
            // Client `0x00887490` and `0x00886ea0`.
            Controller::Orbit { axis, alignment, radius, frequency, circularity } => {
                let any = dice.way();
                let axis = (any + (Vec3::from(*axis).normalize_or(Vec3::Z) - any) * *alignment).normalize_or(Vec3::Z);
                let across = dice.way().reject_from_normalized(axis).normalize_or(axis.any_orthonormal_vector());
                let r = dice.between(*radius);
                let (sin, cos) = (age * dice.between(*frequency).to_radians()).sin_cos();
                aside += (across * cos + axis.cross(across) * sin * dice.between(*circularity)) * r;
            }
            Controller::Angle(range) => seen.angle = dice.between(*range).to_radians(),
            Controller::Spin { range, bipolar } => {
                let way = if *bipolar && dice.roll() < 0.5 { -1.0 } else { 1.0 };
                seen.angle += way * dice.between(*range).to_radians() * age;
            }
            Controller::Size(range) => seen.size = dice.between(*range),
            Controller::ScaleCurve(curve) => seen.size *= at(curve, t)[0],
            Controller::Frame(range) => seen.frame = dice.between(*range),
            Controller::FrameChoice(rows) => seen.frame = frame_of(rows, dice.roll()),
            Controller::FrameSequence { curve: [start, end], seconds, clamp: [low, high] } => {
                let t = seconds.map_or(t, |seconds| age / seconds);
                seen.frame = (start + (end - start) * t).max(*low).min(*high);
            }
            Controller::Color([min, max]) => {
                seen.color = std::array::from_fn(|i| dice.between([min[i], max[i]]));
            }
            Controller::ColorCurve { curve, before_hsv } => {
                let change = at(curve, t);
                for (i, (color, change)) in seen.color.iter_mut().zip(change).enumerate() {
                    if *before_hsv && i == 0 { *color += change } else { *color *= change }
                }
            }
            Controller::Hsv => seen.color = hsv(seen.color),
        }
    }
    if moves {
        aside += speed * age + pull * (0.5 * age * age);
    }
    seen.position += aside * source.scale;
    seen.size = (seen.size * source.scale).max(0.0);
    seen
}

/// The moments of a ribbon's life its corners stand for, head first, as shares of `life`.
pub fn ribbon(beam: Beam, life: f32, age: f32) -> impl Iterator<Item = f32> {
    // Client `0x00877000`: a step is `length * life / segments`, and it shows for `length + 1` lives.
    let head = age / life;
    let tail = (head - beam.length).max(0.0);
    let head = head.min(1.0);
    let steps = ((head - tail) / beam.length * beam.segments as f32).ceil().max(1.0) as u32;
    (0..=steps).map(move |i| head + (tail - head) * i as f32 / steps as f32)
}

/// Where an instance has its emitter in the effect, `clock` seconds after its start.
pub fn stand(instance: &Instance, clock: f32) -> Mat4 {
    let turn = match (instance.direction, instance.rotation) {
        (Some(way), _) => {
            Vec3::from(way).try_normalize().map_or(Quat::IDENTITY, |way| Quat::from_rotation_arc(Vec3::Z, way))
        }
        (_, Some([x, y, z, degrees])) => about([x, y, z], degrees),
        _ => Quat::IDENTITY,
    };
    let spin = instance.spin.map_or(Quat::IDENTITY, |[x, y, z, rate]| about([x, y, z], (rate * clock) % 360.0));
    // Spin and scale are along the effect's axes, not the turned ones (R): in most files the spin's
    // axis is the direction itself, and a ring that points up is scaled in Y to be tall.
    let turned = Mat4::from_scale(instance.scale.into()) * Mat4::from_quat(spin * turn);
    Mat4::from_translation(instance.offset.into()) * turned
}

fn about(axis: [f32; 3], degrees: f32) -> Quat {
    Vec3::from(axis).try_normalize().map_or(Quat::IDENTITY, |axis| Quat::from_axis_angle(axis, degrees.to_radians()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fr_assets::effects::{Unread, parse_particles};

    fn file(text: &str) -> Particles {
        parse_particles(text, &mut Unread::new()).unwrap()
    }

    const FOUNTAIN: &str = r#"<ParticleEntity EndTime="1" Continuous="CONT">
        <SpriteEmitter Name="a" Count="10" TimeDistribution="1" Continuous="FLOW">
          <Shape Type="Circle" Radius="0" LaunchAngle="0"/><LifetimeRange Min="2" Max="2"/>
          <Controller Type="PositionFromShape"/><Controller Type="ApplyVelocity"/>
          <Controller Type="VelocityFromShape"><SpeedRange Min="3" Max="3"/></Controller>
          <Controller Type="ApplyConstantAcceleration" Acceleration="0,-2,0"/>
          <Controller Type="ConstantColor" Color="240,1,1,1"/>
          <Controller Type="ColorCurve" PreHSV="true"><Curve Start="0,1,1,1" End="120,1,1,0"/></Controller>
          <Controller Type="HSVColor"/>
        </SpriteEmitter><Instance Emitter="a" Direction="0,1,0"/></ParticleEntity>"#;

    fn alive(file: &Particles, now: f32, ended: Option<f32>) -> Vec<(f32, u32)> {
        let (instance, emitter) = (&file.instances[0], &file.emitters[0]);
        let windows = windows(file, instance, emitter, now, ended);
        windows.iter().flat_map(|w| (0..emitter.count).filter_map(|slot| birth(emitter, *w, slot, now))).collect()
    }

    #[test]
    fn a_particle_flies_as_its_file_says() {
        let file = file(FOUNTAIN);
        let source = Source { place: stand(&file.instances[0], 0.0), scale: 2.0, bones: &[] };
        let seen = look(&file.emitters[0], &source, 0, Dice::new(1, 0, 0), 2.0, 1.0);
        // Up at 3 m/s for a second, a metre less for the pull, all twice as large.
        assert!(seen.position.distance(Vec3::Y * 4.0) < 1e-4, "{seen:?}");
        // Turned about its own direction it still flies up, and is as tall as the scale in Y says.
        let spun = FOUNTAIN.replace("Direction", r#"Spin="0,1,0,90" Scale=".1,3,.1" Direction"#);
        let tip = stand(&self::file(&spun).instances[0], 1.0).transform_point3(Vec3::Z);
        assert!(tip.distance(Vec3::Y * 3.0) < 1e-4, "{tip}");
        // Halfway from blue to red over magenta.
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        assert!(near(seen.color, [1.0, 0.0, 1.0, 0.5]), "{seen:?}");
        assert!(near(hsv([-240.0, 1.0, 0.5, 1.0]), [0.0, 0.5, 0.0, 1.0]));
        assert!(near(hsv([200.0, 0.0, 0.7, 1.0]), [0.7, 0.7, 0.7, 1.0]));
    }

    #[test]
    fn emitters_flow_burst_repeat_and_end() {
        let make = |whole: &str, flow: &str| file(&FOUNTAIN.replace("CONT", whole).replace("FLOW", flow));
        // Flowing for ever: always ten, none older than its life.
        let flow = make("true", "true");
        assert_eq!((alive(&flow, 0.5, None).len(), alive(&flow, 500.0, None).len()), (3, 10));
        assert!(alive(&flow, 500.0, None).iter().all(|(born, _)| (498.0..=500.0).contains(born)));
        // Stopped: no more births, the last ones live on.
        assert!(alive(&flow, 11.0, Some(10.0)).iter().all(|(born, _)| *born < 10.0));
        assert_eq!(alive(&flow, 12.1, Some(10.0)).len(), 0);
        // One burst over two seconds, but the effect ends after the first.
        let burst = make("false", "false");
        assert_eq!((alive(&burst, 1.5, None).len(), alive(&burst, 4.0, None).len()), (5, 0));
        // A burst in a continuous effect comes again when it is over, every other second here.
        let again = make("true", "false");
        let births = |now| alive(&again, now, None).iter().filter(|(born, _)| *born > now - 0.55).count();
        assert_eq!((births(100.5), births(101.5)), (3, 3));
        // The rocks of a firework: they start when `EndTime` is over, and only the stop ends the file.
        let late = |times: &str| {
            let text = FOUNTAIN.replace("CONT", "false").replace("FLOW", "false").replace(r#"bution="1""#, r#"bution="0""#);
            file(&text.replace(r#""0,1,0"/>"#, &format!(r#""0,1,0">{times}</Instance>"#)))
        };
        let rocks = late(r#"<StartEmission Time="1"/><StopEmission Time="10"/>"#);
        assert_eq!([0.9, 1.5, 3.5].map(|now| alive(&rocks, now, None).len()), [0, 10, 0]);
        assert_eq!((rocks.end, alive(&late(r#"<StartEmission Time="3"/>"#), 3.5, None).len()), (10.0, 10));
    }

    #[test]
    fn a_ribbon_grows_and_leaves() {
        let beam = Beam { segments: 4, length: 0.5 };
        let at = |age| ribbon(beam, 2.0, age).collect::<Vec<_>>();
        assert_eq!(at(0.5), [0.25, 0.125, 0.0]);
        assert_eq!(at(1.0), [0.5, 0.375, 0.25, 0.125, 0.0]);
        assert_eq!(at(2.5), [1.0, 0.875, 0.75]);
    }
}
