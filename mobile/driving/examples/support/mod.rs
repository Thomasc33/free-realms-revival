//! The race lines of the server's own drivers, for the test driver.
#![allow(dead_code)]
use glam::Vec3;
use serde_json::Value;
use std::path::Path;

pub fn json(path: &Path) -> Value {
    let text = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&text).unwrap()
}

pub fn point(value: &Value) -> Vec3 {
    let v = |i: usize| value[i].as_f64().unwrap() as f32;
    Vec3::new(v(0), v(1), v(2))
}

pub struct Track {
    pub start: Vec3,
    pub laps: u64,
    /// From the grid to the lap line, if it lies outside of the lap.
    pub approach: Vec<Vec3>,
    pub round: Vec<Vec3>,
    pub ai_lap: f64,
}

pub fn track(content: &Path, scene: &str) -> Track {
    let ai = json(&content.join("kart_ai.json"));
    let file = if scene == "sg_kt_track" {
        json(&content.join("kart_entry.json"))
    } else {
        json(&content.join(format!("kart_tracks/{scene}.json")))
    };
    let race = &file["race"];
    let gates: Vec<Vec3> = race["gates"].as_array().unwrap().iter().map(|g| point(&g["position"])).collect();
    let pace = &ai["tracks"][scene];
    let round: Vec<Vec3> = match pace["drive_gates"].as_array() {
        Some(order) => order.iter().map(|i| gates[i.as_u64().unwrap() as usize - 1]).collect(),
        None => gates,
    };
    let mut round = round;
    if scene == "ss_kt_track" {
        // The road forks behind checkpoint 27. The server's drivers take the bridge, on rails; the
        // lower road is the one a car finds without a jump, through 30 and 33 to 36.
        let at = |gate: usize| point(&race["gates"][gate - 1]["position"]);
        let fork = round.iter().position(|p| *p == at(28)).expect("the fork");
        let lower = [Vec3::new(740.0, 52.7, 655.5), Vec3::new(716.0, 55.5, 659.0), at(30), at(33), at(34), at(35), at(36)];
        round.splice(fork..fork + 4, lower);
    }
    if scene == "bw_kt_track" {
        // The server's drivers pass through rocks and a hillside at these checkpoints; a car goes round.
        let ways: [(usize, &[[f32; 3]]); 3] = [
            (29, &[[420.0, 26.0, 798.0], [470.0, 18.0, 800.0], [510.0, 15.0, 808.0], [540.0, 13.0, 826.0]]),
            (10, &[[578.0, 54.0, 409.0], [550.0, 54.0, 420.0], [527.0, 57.0, 419.0], [519.0, 56.0, 400.0]]),
            (8, &[[745.0, 36.0, 453.0], [727.0, 38.0, 456.0], [708.0, 39.0, 450.0]]),
        ];
        for (at, way) in ways {
            round.splice(at..=at, way.iter().copied().map(Vec3::from));
        }
    }
    let road = ai["roads"][scene]["approach"].as_array().into_iter().flatten();
    Track {
        start: point(&race["start_position"]),
        laps: race["laps"].as_u64().unwrap(),
        approach: road.map(point).collect(),
        round,
        ai_lap: pace["lap_seconds"].as_f64().unwrap(),
    }
}
