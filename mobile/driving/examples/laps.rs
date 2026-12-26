//! Drive a kart track without a server: `laps <game folder> <scene> [definition] [laps]`.
mod support;
use fr_assets::Packs;
use fr_driving::{car::*, pilot::Pilot, spec::Spec, world::World};
use glam::Vec3;
use std::{path::PathBuf, sync::Arc, time::Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (game, scene) = (PathBuf::from(&args[0]), args[1].as_str());
    let looks = support::json(&game.join("server/content/vehicle_looks.json"));
    let name = args.get(2).map_or("kt_kart08", String::as_str);
    let laps: usize = args.get(3).map_or(1, |n| n.parse().unwrap());
    let bytes: Vec<u8> = serde_json::from_value(looks["definitions"][name].clone()).unwrap();
    let spec = Arc::new(Spec::read(&bytes).unwrap().0);
    let track = support::track(&game.join("server/content"), scene);
    let packs = Packs::open(&game.join("client")).unwrap();
    let began = Instant::now();
    let (world, failures) = World::load(&packs, scene);
    println!("{scene}: {} triangles, {} gates in {:?}; unread: {failures:?}", world.triangles(), world.gates(), began.elapsed());

    let mut line = Pilot::new(&track.round, true, 20.0);
    let towards = track.approach.get(1).copied().unwrap_or(track.round[0]) - track.start;
    // As the server turns it, whatever its track file says (`kart_ai.rs`).
    let heading = towards.x.atan2(towards.z);
    let mut car = Car::new(spec, Pose::new(track.start + Vec3::Y * 0.3, heading));
    let mut approach = (track.approach.len() > 1).then(|| Pilot::new(&track.approach, false, 20.0));
    line.between_walls(&world);
    approach.iter_mut().for_each(|line| line.between_walls(&world));
    if let Some(place) = std::env::var_os("MAP") {
        return map(&world, line.line(), &place.to_string_lossy());
    }
    let mut events = Vec::new();
    let (mut time, mut top, mut lap, mut outs, mut walls, mut air) = (0.0f32, 0.0f32, 0, 0, 0, 0.0);
    let (mut slid, mut was, mut crossed, mut shown) = (0.0, 0.0f32, 0.0, 0.0);
    let mut dt_sum = 0.0;
    let (mut gates, mut halved) = (0, false);
    let began = Instant::now();
    while time < 700.0 && lap < laps {
        let controls = match &mut approach {
            Some(pilot) if !pilot.finished() => pilot.drive(&car, &world, 1.0 / 60.0),
            _ => {
                if approach.take().is_some() {
                    line.start_near(car.pose().position);
                    was = 0.0;
                }
                line.drive(&car, &world, 1.0 / 60.0)
            }
        };
        car.advance(1.0 / 60.0, &controls, &world, &[], &mut events);
        if car.meter() >= 1.0 && name.starts_with("kt") {
            car.empty_meter();
            car.boost();
        }
        time += 1.0 / 60.0;
        dt_sum += 1.0 / 60.0;
        top = top.max(car.velocity().length());
        if car.airborne() {
            air += 1.0 / 60.0;
        }
        if car.sliding() {
            slid += 1.0 / 60.0;
        }
        for event in events.drain(..) {
            match event {
                Event::Out => {
                    outs += 1;
                    println!("  {time:6.1} out at {:.1}", car.pose().position);
                }
                Event::Wall(v) if v > 5.0 => {
                    walls += 1;
                    println!("  {time:6.1} wall {v:.1} m/s at {:.1}", car.pose().position);
                    if v > 15.0 {
                        let (mut near, pose) = (Vec::new(), car.pose());
                        world.touching(pose.position + pose.basis[1] * 0.9, 1.8, &mut near);
                        near.retain(|c| c.normal.y < 0.6);
                        near.iter().for_each(|c| println!("         {:.2} normal {:.2} grip {}", c.point, c.normal, c.surface.grip));
                    }
                }
                Event::Gate { .. } => gates += 1,
                _ => {}
            }
        }
        let done = if approach.is_none() { line.part() } else { 0.0 };
        if done < 0.1 && was > 0.9 && std::mem::take(&mut halved) {
            lap += 1;
            println!("  lap {lap}: {:.1} s (the server's own leader: {:.1})", time - crossed, track.ai_lap);
            crossed = time;
        }
        // Half way round first: the line starts anywhere, and the car near it.
        if done > 0.5 && done < 0.9 {
            halved = true;
        }
        was = done;
        if std::env::var_os("SHOW").is_some() && time - shown > 1.0 {
            shown = time;
            println!("  {time:6.1} {:.1} {:.0} km/h up {:.2} air {} at {done:.3}", car.pose().position, car.speed(), car.pose().basis[1].y, car.airborne());
        }
    }
    println!(
        "{scene} {name}: {lap} laps in {time:.1} s, top {top:.1} m/s, out {outs}, walls {walls}, air {air:.1} s, slid {slid:.1} s, gates {gates}, {:.0}x real time",
        dt_sum / began.elapsed().as_secs_f32()
    );
}

/// Heights from above around `x,y,z`, `STEP` metres apart, `*` where the line runs and `#` where nothing
/// holds a wheel, to see what a car got stuck on.
fn map(world: &World, line: &[Vec3], place: &str) {
    let v: Vec<f32> = place.split(',').map(|n| n.trim().parse().unwrap()).collect();
    let step: f32 = std::env::var("STEP").map_or(2.0, |s| s.parse().unwrap());
    for z in -16..=16 {
        let row = (-18..=18).map(|x| {
            let from = Vec3::new(v[0] + x as f32 * step, v[1] + 4.0, v[2] + z as f32 * step);
            let driven = line.iter().any(|p| (p.x - from.x).abs() <= step * 0.5 && (p.z - from.z).abs() <= step * 0.5 && (p.y - v[1]).abs() < 12.0);
            let ground = world.ray(from, Vec3::NEG_Y, 30.0);
            let mark = if driven { '*' } else if ground.is_some_and(|c| c.surface.grip == 0) { '#' } else { ' ' };
            ground.map_or(format!("  . {mark}"), |c| format!("{:4.w$}{mark}", c.point.y, w = usize::from(step < 1.0)))
        });
        println!("{:4.0} {}", v[2] + z as f32 * step, row.collect::<String>());
    }
}
