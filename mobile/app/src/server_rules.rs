//! Whether walking here agrees with the server: its terrain, its placed objects, its speed limit.
//! Needs an installed game in `FREEREALMS_GAME` (with `client` and `server`), and skips without.
use crate::{
    actor::{Player, Wish},
    gpu::{Gpu, Options},
    library::{Library, chunk_at},
    scene::Layouts,
    surface,
};
use fr_assets::{Packs, terrain};
use glam::{Vec2, Vec3};
use osfr_tools::terrain::Terrain;
use std::{path::PathBuf, sync::Arc};

#[test]
fn walks_through_the_village_keep_to_the_servers_ground_and_walls() {
    let Some(game) = std::env::var_os("FREEREALMS_GAME").map(PathBuf::from) else { return };
    const ZONE: u32 = 0;
    const DT: f32 = 1.0 / 30.0;
    const STEPS: u32 = 96;
    /// The server's limit on foot, `movement.rs`.
    const FASTEST: f32 = 10.0;
    let village = Vec3::new(-1904.0, -39.7, 413.0);
    let server = Terrain::load_paged(&game.join("server/terrain")).unwrap();
    let gpu = Arc::new(Gpu::new(&surface::instance(), None, Options::default()).unwrap());
    let layouts = Arc::new(Layouts::new(&gpu.device));
    let library = Library::new(Packs::open(&game.join("client")).unwrap(), gpu, layouts);
    let layers = terrain::parse_layers(&library.read("FabledRealms.gzne").unwrap()).unwrap();
    let (cx, cz) = chunk_at(village);
    let around = (cx - 1..=cx + 1).flat_map(|x| (cz - 1..=cz + 1).map(move |z| (x, z)));
    let regions: Vec<_> = around.filter_map(|at| library.region("FabledRealms", at, &layers).unwrap()).collect();
    let grounds: Vec<_> = regions.iter().map(|r| &r.ground).collect();

    let mut seed = 7u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let (mut steps, mut through, mut off, mut stopped, mut fastest) = (0u32, Vec::new(), Vec::new(), 0u32, 0.0f32);
    for _ in 0..400 {
        let start = village + Vec3::new(random() - 0.5, 0.0, random() - 0.5) * 240.0;
        let Some(y) = server.height_at(ZONE, start.x, start.z) else { continue };
        // Not from inside a rock or a wall, where nobody arrives.
        let start = Vec3::new(start.x, y, start.z);
        let open = |way: Vec3| !server.obstacles().segment_blocked(ZONE, start.into(), (start + way).into(), 0.3, 2.0);
        if ![Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z].into_iter().all(|way| open(way * 1.5)) {
            continue;
        }
        let mut player = Player::new(start, 0.0);
        if !player.settle(&grounds) {
            continue;
        }
        let walk = Vec2::from_angle(random() * std::f32::consts::TAU);
        let begin = player.feet;
        for _ in 0..STEPS {
            // One step at a time: a longer line would cut the corners that the walk goes round.
            let from = player.feet;
            player.step(Wish { walk, ..Wish::default() }, &grounds, DT);
            let to = player.feet;
            steps += 1;
            stopped += u32::from(from.distance(to) < 0.05);
            // Knee to head, as a follower walks; a jump down passes over edges a walk does not.
            if player.standing() && server.obstacles().segment_blocked(ZONE, from.into(), to.into(), 0.9, 1.6) {
                through.push((from, to));
            }
            if player.standing()
                && let Some(floor) = server.floor_at(ZONE, (to + Vec3::Y * 0.3).into())
                && (floor - to.y).abs() > 0.3
            {
                off.push((to, floor));
            }
        }
        let way = player.feet - begin;
        fastest = fastest.max(Vec2::new(way.x, way.z).length() / (STEPS as f32 * DT));
    }
    println!(
        "{steps} steps, {stopped} held by walls; {} cross a server wall, {} stand off the server's floor; \
         fastest {fastest:.2} m/s",
        through.len(),
        off.len()
    );
    through.iter().take(12).for_each(|(a, b)| println!("through {a} -> {b}"));
    off.iter().take(8).for_each(|(at, floor)| println!("at {at}, server floor {floor}"));
    assert!(steps > 15_000 && fastest < FASTEST);
    assert!(through.len() as u32 * 1000 < steps && off.len() as u32 * 50 < steps);
}
