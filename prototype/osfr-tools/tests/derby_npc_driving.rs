//! (R) Server-driven Derby opponents: authored starts and ring placement, competing
//! for opponents, clearing collisions, following the local road, and crediting hits.
//!
//! These tests drive `DerbyService` directly with explicit clocks; the route tests that enter the
//! shipped rows through a real gateway live in `derby_rows.rs`.

use std::collections::{BTreeMap, BTreeSet};

#[path = "support/derby_play.rs"]
mod derby_play;

use osfr_tools::derby::{
    DerbyAction, DerbyDriver, DerbyGoal, DerbyMessage, DerbyPhase, DerbyRules, DerbyService,
    DerbyVehicleTemplate, NpcDriving, ParticipantKey, VehicleHitReport, VehiclePose, decode_inner,
    encode_inner,
};

const HUMAN: ParticipantKey = ParticipantKey(0x1000_0000_0000_0001);
const INSTANCE: i32 = 931;
const ROW: i32 = 607;
const START: [f32; 3] = [100.0, 6.0, 200.0];

fn driving() -> NpcDriving {
    NpcDriving {
        pose_interval_ms: 100,
        speed_mps: 12.0,
        turn_rate_deg_s: 90.0,
        spawn_radius_m: 12.0,
        bump_impact: 5.0,
        bump_interval_ms: 1_500,
        human_chasers: 4,
    }
}

fn template() -> DerbyVehicleTemplate {
    DerbyVehicleTemplate {
        name: Vec::new(),
        definition: vec![1, 2, 3],
        start_transform_bits: [0; 16],
        unknown_flag: false,
        unknown_value_bits: 0,
    }
}

fn service(rules: DerbyRules, driving: Option<NpcDriving>) -> DerbyService {
    let mut service = DerbyService::new(INSTANCE, ROW, HUMAN, template(), rules, Vec::new()).unwrap();
    service.set_npc_driving(driving).unwrap();
    service
}

fn pose_packet(key: ParticipantKey, position: [f32; 3]) -> Vec<u8> {
    let transform = [
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        position[0],
        position[1],
        position[2],
        1.0,
    ];
    encode_inner(&DerbyMessage::VehiclePose(VehiclePose {
        key,
        transform_bits: transform.map(f32::to_bits),
        vector_a_bits: [0; 4],
        vector_b_bits: [0; 4],
        controls_bits: [0; 3],
        flags: [0; 4],
        sequence: 1,
    }))
    .unwrap()
}

fn grid_car(at: [f32; 3]) -> DerbyVehicleTemplate {
    let DerbyMessage::VehiclePose(pose) = decode_inner(&pose_packet(HUMAN, at)).unwrap() else {
        unreachable!()
    };
    DerbyVehicleTemplate { start_transform_bits: pose.transform_bits, ..template() }
}

fn register_grid(service: &mut DerbyService, humans: &[ParticipantKey]) -> Vec<DerbyAction> {
    service.offer_packet().unwrap();
    service.handle_minigame_packet(&derby_play::start_request(INSTANCE)).unwrap();
    humans.iter().flat_map(|&key| {
        service.handle_client(key, &derby_play::register_for(key), 0).unwrap()
    }).collect()
}

/// Offer, Go, register, the client-owned phase gates and the countdown: Running from `4_100` ms.
fn run_to_live(service: &mut DerbyService) {
    run_drivers_to_live(service, &[HUMAN]);
}

fn run_drivers_to_live(service: &mut DerbyService, humans: &[ParticipantKey]) {
    register_grid(service, humans);
    count_down(service, humans);
}

fn count_down(service: &mut DerbyService, humans: &[ParticipantKey]) {
    for phase in 3..=8 {
        for &key in humans {
            service.handle_client(key, &derby_play::phase_for(key, phase), phase as u64).unwrap();
        }
    }
    for count in (0..=4).rev() {
        for &key in humans {
            service.handle_client(key, &derby_play::countdown_for(key, count),
                100 + u64::from(4 - count) * 1_000).unwrap();
        }
    }
    assert_eq!(service.phase(), DerbyPhase::Running);
}

fn messages(actions: &[DerbyAction]) -> Vec<DerbyMessage> {
    actions
        .iter()
        .map(|action| decode_inner(&action.packet).unwrap())
        .collect()
}

/// The NPC poses in `actions`, as `(key, position)`.
fn npc_poses(actions: &[DerbyAction]) -> Vec<(ParticipantKey, [f32; 3])> {
    messages(actions)
        .into_iter()
        .filter_map(|message| match message {
            DerbyMessage::VehiclePose(pose) if pose.key != HUMAN => Some((
                pose.key,
                [12, 13, 14].map(|slot| f32::from_bits(pose.transform_bits[slot])),
            )),
            _ => None,
        })
        .collect()
}

fn gap(left: [f32; 3], right: [f32; 3]) -> f32 {
    (left[0] - right[0]).hypot(left[2] - right[2])
}

fn npc_keys(service: &DerbyService) -> Vec<ParticipantKey> {
    (1..=7)
        .map(|slot| ParticipantKey(0xd000_0000_0000_0000 | ((INSTANCE as u64) << 8) | slot))
        .inspect(|key| assert!(service.driver(*key).is_some_and(|npc| !npc.human)))
        .collect()
}

fn tick_parked(service: &mut DerbyService, now: u64) -> Vec<DerbyAction> {
    service.handle_client(HUMAN, &pose_packet(HUMAN, START), now).unwrap();
    service.tick(now).unwrap()
}

/// Tick every 100 ms from `from_ms` until `done`, at most `ticks` times; returns the clock.
fn tick_until(
    service: &mut DerbyService,
    from_ms: u64,
    ticks: u64,
    mut done: impl FnMut(&DerbyService) -> bool,
) -> u64 {
    let mut now = from_ms;
    for _ in 0..ticks {
        if done(service) {
            break;
        }
        tick_parked(service, now);
        now += 100;
    }
    now
}

#[test]
fn grid_cars_settle_from_their_authored_height_without_repeated_pre_go_corrections() {
    let mut svc = service(DerbyRules::default(), Some(driving()));
    let mut grid = [0; 16];
    grid[13] = 15.0_f32.to_bits();
    svc.set_npc_vehicles(vec![DerbyVehicleTemplate {
        name: vec![], definition: vec![1, 2, 3], start_transform_bits: grid,
        unknown_flag: false, unknown_value_bits: 0,
    }]).unwrap();
    let setup = messages(&register_grid(&mut svc, &[HUMAN]));
    assert!(setup.iter().any(|m| matches!(m, DerbyMessage::CreateVehicle(v)
        if v.key != HUMAN && v.start_transform_bits == grid)));
    assert!(npc_poses(&svc.tick(100).unwrap()).is_empty());
    for phase in 3..=8 {
        let packet = encode_inner(&DerbyMessage::PlayerPhase { key: HUMAN, phase }).unwrap();
        svc.handle_client(HUMAN, &packet, 200 + phase as u64).unwrap();
    }
    for count in (0..=4).rev() {
        let now = 500 + u64::from(4 - count) * 1_000;
        assert!(npc_poses(&svc.tick(now).unwrap()).is_empty(), "before GO: {count}");
        let packet = encode_inner(&DerbyMessage::CountdownStatus { key: HUMAN, count }).unwrap();
        svc.handle_client(HUMAN, &packet, now).unwrap();
    }
    assert_eq!(svc.phase(), DerbyPhase::Running);
    assert!(!npc_poses(&svc.tick(4_600).unwrap()).is_empty());
}

#[test]
fn inert_npcs_never_move_without_npc_driving() {
    let mut service = service(DerbyRules::default(), None);
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    for step in 0..50 {
        let actions = service.tick(4_300 + step * 100).unwrap();
        assert!(npc_poses(&actions).is_empty(), "step {step}");
    }
}

#[test]
fn driven_npcs_wait_for_a_human_pose_then_ring_it() {
    let mut service = service(DerbyRules::default(), Some(driving()));
    run_to_live(&mut service);
    let before = service.tick(4_200).unwrap();
    assert!(
        npc_poses(&before).is_empty(),
        "no human pose, nobody placed"
    );

    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_250)
        .unwrap();
    let placed = npc_poses(&service.tick(4_400).unwrap());
    assert_eq!(placed.len(), 7, "all seven NPCs appear at once");
    for (key, position) in &placed {
        assert!(npc_keys(&service).contains(key));
        assert!((gap(*position, START) - 12.0).abs() < 0.01, "{position:?}");
        assert_eq!(position[1], START[1], "the ring keeps the human's height");
    }
    let keys: BTreeSet<_> = placed.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys.len(), 7);
}

/// The client interpolates AI cars from their poses, so a moving car sends its speed.
#[test]
fn a_moving_ai_car_reports_its_velocity() {
    let mut derby = service(DerbyRules::default(), Some(driving()));
    run_to_live(&mut derby);
    derby
        .handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 0.0, 0.0]), 4_000)
        .unwrap();
    let previous: BTreeMap<_, _> = npc_poses(&derby.tick(4_200).unwrap()).into_iter().collect();
    let mut moving = false;
    for msg in messages(&derby.tick(4_300).unwrap()) {
        if let DerbyMessage::VehiclePose(pose) = msg {
            let before = previous[&pose.key];
            let v = pose.vector_a_bits.map(f32::from_bits);
            for i in 0..3 {
                let dx = f32::from_bits(pose.transform_bits[12 + i]) - before[i];
                assert!((dx - 0.1 * v[i]).abs() < 0.001);
            }
            let speed = v[0].hypot(v[2]);
            moving |= speed > 0.1;
            assert!(speed <= driving().speed_mps + 0.01);
        }
    }
    assert!(moving, "a moving chassis reports its velocity");
}

#[test]
fn driven_npcs_close_in_bump_and_hurt_the_human() {
    let mut service = service(DerbyRules::default(), Some(driving()));
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    let mut bumpers = BTreeSet::new();
    let mut now = 4_300;
    for _ in 0..1_200 {
        for message in messages(&tick_parked(&mut service, now)) {
            if let DerbyMessage::VehicleHit(report) = message {
                bumpers.insert(report.reporter);
                let impact = f32::from_bits(report.impact_bits);
                assert!(impact > 0.0 && impact <= 4.0 * driving().bump_impact);
            }
        }
        now += 100;
        if service.driver(HUMAN).unwrap().damage_received > 0 {
            break;
        }
    }
    let human = service.driver(HUMAN).unwrap();
    assert!(
        human.damage_received > 0,
        "an NPC reaches the human within two minutes"
    );
    assert!(bumpers.iter().all(|key| npc_keys(&service).contains(key)));
    let dealt: u32 = npc_keys(&service)
        .into_iter()
        .map(|key| service.driver(key).unwrap().damage_dealt)
        .sum();
    assert!(
        dealt >= human.damage_received,
        "the damage is credited to the NPCs"
    );
}

#[test]
fn a_chaser_backs_clear_after_a_ram_before_accelerating_again() {
    let npc = NpcDriving { bump_interval_ms: 10_000, ..driving() };
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    let mut bumper = None;
    let mut cleared = false;
    for now in (4_300..14_300).step_by(100) {
        for msg in messages(&tick_parked(&mut derby, now)) {
            match msg {
                DerbyMessage::VehicleHit(hit) if hit.other == HUMAN && bumper.is_none() => {
                    bumper = Some((hit.reporter, now));
                }
                DerbyMessage::VehiclePose(pose) if bumper.is_some_and(|(key, _)| key == pose.key) => {
                    let distance = gap([12, 13, 14].map(|i| f32::from_bits(pose.transform_bits[i])), START);
                    let [gas, reverse, _] = pose.controls_bits.map(f32::from_bits);
                    if reverse > 0.0 {
                        assert_eq!(gas, 0.0);
                        cleared |= distance > radius;
                    } else if cleared && gas > 0.0 {
                        assert!(now - bumper.unwrap().1 < npc.bump_interval_ms,
                            "the cooldown limits damage, not the next drive");
                        return;
                    }
                }
                _ => {}
            }
        }
    }
    panic!("no chaser reversed out of contact and made another approach");
}

#[test]
fn a_chaser_opens_a_runway_even_when_its_reverse_lane_is_obstructed() {
    // Head-on, rounding alone decides to which side it backs out. Either must do.
    for hair in [0.0, 1e-5, -1e-5] {
        run_up_with_an_obstructed_reverse_lane(hair);
    }
}

fn run_up_with_an_obstructed_reverse_lane(hair: f32) {
    let blocker = ParticipantKey(HUMAN.0 + 1);
    let npc = NpcDriving { human_chasers: 1, bump_interval_ms: 600, ..driving() };
    let rules = DerbyRules { max_drivers: 3, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    assert!(derby.add_human(blocker, template()).unwrap());
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, -18.0])]).unwrap();
    run_drivers_to_live(&mut derby, &[HUMAN, blocker]);
    let goal = [0.0, 6.0, 0.0];
    let mut obstruction = [70.0, 6.0, 70.0];
    let mut hit_site = None;
    let mut widest = 0.0_f32;
    for now in (4_200..34_200).step_by(100) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
        derby.handle_client(blocker, &pose_packet(blocker, obstruction), now).unwrap();
        let mut at = None;
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(pose) if derby.driver(pose.key).is_some_and(|d| !d.human) => {
                    let m = pose.transform_bits.map(f32::from_bits);
                    let next = [m[12], m[13], m[14]];
                    if let Some(site) = hit_site {
                        widest = widest.max(gap(next, site));
                        assert!(gap(next, obstruction) >= 0.8 * radius - 0.01,
                            "escape cut through the parked car");
                    }
                    at = Some(next);
                }
                DerbyMessage::VehicleHit(hit) => {
                    assert_eq!(hit.other, HUMAN, "a bystander is not the assigned victim");
                    let next = at.unwrap();
                    assert!(gap(next, goal) <= 0.8 * radius);
                    if hit_site.is_some() {
                        assert!(widest > 2.0 * radius, "only {widest} m between ram attempts");
                        return;
                    }
                    hit_site = Some(next);
                    // Close the lane this car just drove in on. A timed reverse pulse
                    // into the blocker and an immediate return to the victim is not a run-up.
                    obstruction = [next[0] + hair, next[1], next[2] - radius];
                }
                _ => {}
            }
        }
    }
    panic!("no second contact after clearing the blocked lane; widest {widest}");
}

#[test]
fn a_challenger_steers_ahead_of_a_crossing_driver_but_hits_only_its_real_pose() {
    let npc = driving();
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [-0.6, 6.0, 24.0]), 4_200).unwrap();
    derby.tick(4_200).unwrap();
    for now in (4_300..14_300).step_by(100) {
        let crossed = [(now - 4_300) as f32 * 0.006, 6.0, 24.0];
        derby.handle_client(HUMAN, &pose_packet(HUMAN, crossed), now).unwrap();
        let mut at = None;
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(p) => {
                    let m = p.transform_bits.map(f32::from_bits);
                    if now == 4_300 {
                        assert!(m[8] > 0.0, "aim ahead while the observed target is still dead ahead");
                    }
                    at = Some([m[12], m[13], m[14]]);
                }
                DerbyMessage::VehicleHit(hit) if hit.other == HUMAN => {
                    assert!(gap(at.unwrap(), crossed) <= 0.8 * radius);
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("did not convert the crossing approach into a real contact");
}

#[test]
fn a_rival_breaks_a_no_contact_orbit_and_returns_to_the_fight() {
    let npc = driving();
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    let mut at = [0.0, 6.0, 0.0];
    derby.set_npc_vehicles(vec![grid_car(at)]).unwrap();
    run_to_live(&mut derby);
    let mut heading = 0.0_f32;
    let mut straight_from = at;
    let mut turn = 0.0;
    let mut parked = None;
    for now in (4_200..30_200).step_by(100) {
        // Keep the rival on the starboard beam: ordinary point pursuit goes
        // round and round with zero range gain and no contact to trigger release.
        let (s, c) = heading.sin_cos();
        let goal = parked.unwrap_or([at[0] + 2.5 * radius * c, at[1], at[2] - 2.5 * radius * s]);
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(p) => {
                    let m = p.transform_bits.map(f32::from_bits);
                    let next = m[8].atan2(m[10]);
                    turn += (next - heading).sin().atan2((next - heading).cos()).abs();
                    heading = next;
                    at = [m[12], m[13], m[14]];
                    if turn > 0.45 || now < 6_200 {
                        straight_from = at;
                        turn = 0.0;
                    }
                    if parked.is_none() && gap(at, straight_from) >= 2.0 * radius {
                        parked = Some([at[0] + 3.0 * radius * m[8], at[1], at[2] + 3.0 * radius * m[10]]);
                    }
                }
                DerbyMessage::VehicleHit(hit) => {
                    assert!(parked.is_some() && hit.other == HUMAN && gap(at, goal) <= 0.8 * radius);
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("did not drive out of the orbit on a straight line and re-engage; exit {parked:?}");
}

#[test]
fn a_free_challenger_prefers_the_reachable_parked_driver_to_a_nearer_departing_one() {
    let moving = ParticipantKey(HUMAN.0 + 1);
    let npc = NpcDriving { human_chasers: 0, ..driving() };
    let rules = DerbyRules { max_drivers: 3, ..DerbyRules::default() };
    let mut derby = service(rules, Some(npc));
    assert!(derby.add_human(moving, template()).unwrap());
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    run_drivers_to_live(&mut derby, &[HUMAN, moving]);
    let parked = [-8.0, 6.0, 28.0];
    derby.handle_client(moving, &pose_packet(moving, [8.0, 6.0, 22.8]), 4_100).unwrap();
    for now in (4_200..12_200).step_by(100) {
        let departing = [8.0, 6.0, 24.0 + (now - 4_200) as f32 * 0.012];
        derby.handle_client(moving, &pose_packet(moving, departing), now).unwrap();
        derby.handle_client(HUMAN, &pose_packet(HUMAN, parked), now).unwrap();
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(p) if now == 4_300 => {
                    assert!(f32::from_bits(p.transform_bits[8]) < 0.0,
                        "chose the faster departing car despite the open parked rival");
                }
                DerbyMessage::VehicleHit(hit) => {
                    assert_eq!(hit.other, HUMAN);
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("did not finish the run at the parked rival");
}

#[test]
fn a_rival_leaves_the_screened_center_of_a_pile_for_an_exposed_bumper() {
    let front = ParticipantKey(HUMAN.0 + 1);
    let wing = ParticipantKey(HUMAN.0 + 2);
    let npc = NpcDriving { human_chasers: 0, ..driving() };
    let mut derby = service(DerbyRules { max_drivers: 4, ..DerbyRules::default() }, Some(npc));
    for key in [front, wing] { assert!(derby.add_human(key, template()).unwrap()); }
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    run_drivers_to_live(&mut derby, &[HUMAN, front, wing]);
    for now in (4_200..12_200).step_by(100) {
        // Start on a straight line to the center car. The nearer of the two arriving
        // cars then screens its bumper, well beyond the local steering lookahead.
        let (outer, side) = if now < 4_400 { (70.0, -70.0) } else { (2.5, -8.0) };
        for (key, at) in [(HUMAN, [0.0, 6.0, 36.0]), (front, [outer, 6.0, 30.0]),
            (wing, [side, 6.0, 36.0])] {
            derby.handle_client(key, &pose_packet(key, at), now).unwrap();
        }
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(p) if now == 4_700 => {
                    assert!(f32::from_bits(p.transform_bits[8]) > 0.0,
                        "still pointing at the screened center instead of the exposed bumper");
                }
                DerbyMessage::VehicleHit(hit) => {
                    assert_eq!(hit.other, front);
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("failed to reach the exposed opponent");
}

#[test]
fn four_rivals_share_opponents_and_keep_their_car_bodies_apart() {
    // The owner's five-car lobby had four nominal human chasers. It still needs
    // AI-vs-AI hits as well as pressure on the human.
    let rules = DerbyRules { max_drivers: 5, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(driving()));
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    let (mut rammed_human, mut rammed_rival) = (false, false);
    for now in (4_300..12_300).step_by(100) {
        let step = tick_parked(&mut derby, now);
        let cars = npc_poses(&step);
        for (i, (_, at)) in cars.iter().enumerate() {
            for (_, other) in &cars[..i] {
                assert!(gap(*at, *other) > radius / 2.0, "overlapping rivals at {now}");
            }
        }
        for message in messages(&step) {
            if let DerbyMessage::VehicleHit(hit) = message {
                rammed_human |= hit.other == HUMAN;
                rammed_rival |= hit.other != HUMAN;
            }
        }
    }
    assert!(rammed_human && rammed_rival, "both types of participant can be hit");
}

#[test]
fn a_rival_hit_by_a_human_drives_out_of_contact() {
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(driving()));
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    let (key, mut at) = npc_poses(&derby.tick(4_300).unwrap())[0];
    at[0] -= 0.8 * radius;
    derby.handle_client(HUMAN, &pose_packet(HUMAN, at), 4_380).unwrap();
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: HUMAN, other: key, impact_bits: 5.0f32.to_bits(),
    })).unwrap();
    derby.handle_client(HUMAN, &hit, 4_390).unwrap();
    let mut distance = 0.8 * radius;
    for now in (4_400..=5_000).step_by(100) {
        let (_, after) = npc_poses(&derby.tick(now).unwrap())[0];
        let next = gap(at, after);
        assert!(next >= distance, "the struck rival moved into the player");
        distance = next;
        if distance > radius { return; }
    }
    panic!("the struck rival did not reverse beyond contact");
}

#[test]
fn an_airborne_human_does_not_lift_a_distant_chaser() {
    let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() }, Some(driving()));
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    let (_, from) = npc_poses(&derby.tick(4_300).unwrap())[0];
    let jump = [START[0], START[1] + 15.0, START[2]];
    derby.handle_client(HUMAN, &pose_packet(HUMAN, jump), 4_310).unwrap();
    let (_, after) = npc_poses(&derby.tick(4_400).unwrap())[0];
    assert!(gap(after, jump) < gap(from, jump), "still pursuing horizontally");
    assert_eq!(after[1], from[1], "an opponent's jump is not the local road height");
}

#[test]
fn disconnecting_an_airborne_target_redirects_the_chaser_to_a_live_driver() {
    let other = ParticipantKey(HUMAN.0 + 1);
    let mut derby = service(DerbyRules { max_drivers: 3, ..DerbyRules::default() }, Some(driving()));
    assert!(derby.add_human(other, template()).unwrap());
    run_drivers_to_live(&mut derby, &[HUMAN, other]);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    let high = [START[0] + 20.0, START[1] + 4.0, START[2]];
    derby.handle_client(other, &pose_packet(other, high), 4_210).unwrap();
    let (_, placed) = npc_poses(&derby.tick(4_300).unwrap())[0];
    let (_, right) = npc_poses(&derby.tick(4_400).unwrap())[0];
    assert!(right[0] > placed[0] && right[1] == placed[1]);
    derby.disconnect(other).unwrap();
    // Losing the opponent shouldn't cause an immediate 180 degree snap.
    let (_, turning) = npc_poses(&derby.tick(4_500).unwrap())[0];
    assert!(turning[0] >= right[0]);
    for now in (4_600..10_000).step_by(100) {
        let step = tick_parked(&mut derby, now);
        if messages(&step).iter().any(|m| matches!(m, DerbyMessage::VehicleHit(h) if h.other == HUMAN)) {
            return;
        }
    }
    panic!("chaser never completed the turn back to the remaining human");
}

#[test]
fn a_challenger_waits_for_a_fresh_pose_before_claiming_a_human_impact() {
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let mut derby = service(rules, Some(driving()));
    run_to_live(&mut derby);
    let DerbyMessage::VehiclePose(mut moving) = decode_inner(&pose_packet(HUMAN, START)).unwrap() else {
        unreachable!()
    };
    moving.vector_a_bits[2] = 12.0_f32.to_bits();
    derby.handle_client(HUMAN, &encode_inner(&DerbyMessage::VehiclePose(moving)).unwrap(), 4_200).unwrap();
    let mut next = None;
    for now in (4_200..=8_200).step_by(100) {
        let step = derby.tick(now).unwrap();
        let (_, at) = npc_poses(&step)[0];
        assert!(!messages(&step).iter().any(|m| matches!(m, DerbyMessage::VehicleHit(_))));
        if gap(at, START) <= 5.0 {
            next = Some(now + 100);
            break;
        }
    }
    let next = next.expect("the rival still pursued the last known position to its bumpers");
    assert_eq!(derby.driver(HUMAN).unwrap().damage_received, 0);

    let mut distant = derby.clone();
    let away = [START[0], START[1], START[2] + 24.0];
    distant.handle_client(HUMAN, &pose_packet(HUMAN, away), next).unwrap();
    distant.tick(next).unwrap();
    assert_eq!(distant.driver(HUMAN).unwrap().damage_received, 0, "no hit at the abandoned site");
    assert!((next..=next + 200).step_by(100).any(|now| messages(&tick_parked(&mut derby, now))
        .iter().any(|m| matches!(m, DerbyMessage::VehicleHit(h) if h.other == HUMAN))));
    assert!(derby.driver(HUMAN).unwrap().damage_received > 0, "the stale approach spent no cooldown");
}

#[test]
fn a_ready_rival_relays_the_pursuit_when_the_parked_driver_pulls_away() {
    let rules = DerbyRules { max_drivers: 5, ..DerbyRules::default() };
    let npc = NpcDriving { human_chasers: 1, bump_interval_ms: 10_000, ..driving() };
    let mut derby = service(rules, Some(npc));
    derby.set_npc_vehicles(vec![
        grid_car([0.0, 6.0, -10.0]), grid_car([0.0, 6.0, -25.0]),
        grid_car([40.0, 6.0, -35.0]), grid_car([45.0, 6.0, -35.0]),
    ]).unwrap();
    run_to_live(&mut derby);
    let mut first = None;
    let mut hit_moving = false;
    let mut rivals_fought = false;
    for now in (4_200u64..12_200).step_by(100) {
        // The old victim starts driving out of the crowd after the first impact.
        let z = first.map_or(0.0, |(_, at)| (now - at) as f32 * 0.004);
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, z]), now).unwrap();
        let mut latest_pose = None;
        for msg in messages(&derby.tick(now).unwrap()) {
            if let DerbyMessage::VehiclePose(p) = msg {
                latest_pose = Some((p.key, [12, 13, 14].map(|i| f32::from_bits(p.transform_bits[i]))));
            } else if let DerbyMessage::VehicleHit(hit) = msg {
                if hit.other != HUMAN {
                    rivals_fought = true;
                } else {
                    let (key, position) = latest_pose.unwrap();
                    assert_eq!(key, hit.reporter);
                    assert!(gap(position, [0.0, 6.0, z]) <= 4.0, "reversed before bumper contact");
                    if let Some((key, _)) = first {
                        hit_moving |= key != hit.reporter && z > 10.0;
                    } else {
                        first = Some((hit.reporter, now));
                    }
                }
            }
        }
    }
    assert!(first.is_some(), "a challenger reached the parked car");
    assert!(hit_moving, "another live rival followed and hit it before the first could ram again");
    assert!(rivals_fought, "off-duty rivals fought rather than forming a convoy");
}

#[test]
fn a_challenger_rounds_an_intervening_car_without_a_pose_or_velocity_snap() {
    for moving in [false, true] {
        pass_intervening_car(moving);
    }
}

fn pass_intervening_car(moving: bool) {
    let other = ParticipantKey(HUMAN.0 + 1);
    let npc = NpcDriving { human_chasers: 1, pose_interval_ms: 50, ..driving() };
    let rules = DerbyRules { max_drivers: 3, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    assert!(derby.add_human(other, template()).unwrap());
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    run_drivers_to_live(&mut derby, &[HUMAN, other]);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 28.0]), 4_200).unwrap();
    derby.handle_client(other, &pose_packet(other, [0.0, 6.0, 50.0]), 4_200).unwrap();
    derby.tick(4_200).unwrap();
    let mut obstacle = [0.0, 6.0, 13.0];
    derby.handle_client(other, &pose_packet(other, obstacle), 4_220).unwrap();
    let (mut last, mut at, mut yaw) = (4_200, [0.0_f32, 6.0, 0.0], 0.0_f32);
    let (mut detoured, mut hit_goal) = (false, false);
    let (mut last_rate, mut pass_side) = (0.0_f32, 0.0_f32);
    let mut turned = [false; 2];
    let mut now = last;
    for dt in [62, 95, 50, 650, 70].into_iter().cycle().take(120) {
        now += dt;
        if moving {
            let t = (now - 4_200) as f32 / 1_000.0;
            obstacle[0] = 0.4 * (t * 2.0).sin();
            obstacle[2] = 13.0 + t.min(3.0);
        }
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 28.0]), now).unwrap();
        derby.handle_client(other, &pose_packet(other, obstacle), now).unwrap();
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehiclePose(p) => {
                    let m = p.transform_bits.map(f32::from_bits);
                    let next = [m[12], m[13], m[14]];
                    let h = m[8].atan2(m[10]);
                    let change = (h - yaw).sin().atan2((h - yaw).cos());
                    let seconds = (p.sequence - last) as f32 / 1_000.0;
                    let movement_time = seconds.min(0.1); // No replay of an entire stalled tick.
                    assert!(change.abs() <= npc.turn_rate_deg_s.to_radians() * movement_time + 0.001);
                    let rate = f32::from_bits(p.vector_b_bits[1]);
                    assert!((rate - change / seconds).abs() < 0.001);
                    if seconds <= 0.1 {
                        assert!((rate - last_rate).abs() < npc.turn_rate_deg_s.to_radians() * 0.8,
                            "one steering sample must not throw the chassis into the other lock");
                    }
                    last_rate = rate;
                    let wheel = f32::from_bits(p.controls_bits[2]);
                    assert!((-1.0..=1.0).contains(&wheel));
                    if wheel.abs() > 0.1 && rate * wheel > 0.0 {
                        turned[usize::from(wheel > 0.0)] = true;
                    }
                    for i in [0, 2] {
                        let v = f32::from_bits(p.vector_a_bits[i]);
                        assert!(((next[i] - at[i]) / seconds - v).abs() < 0.001);
                    }
                    let [vx, _, vz, _] = p.vector_a_bits.map(f32::from_bits);
                    assert!((vx * m[10] - vz * m[8]).abs() < 0.001, "chassis sliding sideways");
                    assert!(gap(next, obstacle) >= 0.8 * radius - 0.001, "cut through a bystander");
                    let ceiling = 3.6 * npc.speed_mps; // a released boost can coast
                    assert!(gap(next, at) <= movement_time * ceiling + 0.001, "position snap");
                    detoured |= next[0].abs() > radius * 0.65;
                    if next[2] <= obstacle[2] && next[0].abs() > radius * 0.4 {
                        if pass_side == 0.0 { pass_side = next[0].signum(); }
                        assert!(next[0] * pass_side > 0.0, "changed sides before passing");
                    }
                    (last, at, yaw) = (p.sequence, next, h);
                }
                DerbyMessage::VehicleHit(hit) => {
                    assert_ne!(hit.other, other, "switched targets when a bystander cut in");
                    hit_goal |= hit.other == HUMAN;
                }
                _ => {}
            }
        }
        if hit_goal { break; }
    }
    assert!(detoured && hit_goal, "the chaser must pass the obstruction and finish its approach");
    assert!(turned == [true, true] && pass_side != 0.0, "steer out, then back onto the pursuit line");
}

#[test]
fn independent_rivals_follow_the_local_chassis_surface_not_the_targets_altitude() {
    use osfr_tools::derby::DrivingSurface;
    let mut derby = service(DerbyRules { max_drivers: 3, ..DerbyRules::default() }, Some(driving()));
    // Bilinear patch with both along-track and cross-track grade.
    let grid = DrivingSurface {
        banks: vec![],
        origin_xz: [80.0, 190.0], cell_m: 20.0, columns: 3,
        chassis_y: vec![0.0, 2.0, 4.0, 10.0, 14.0, 18.0],
        barriers: Vec::new(),
    };
    derby.set_driving_surface(grid.into()).unwrap();
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [START[0], 40.0, START[2]]), 4_200).unwrap();
    let placed: BTreeMap<_, _> = npc_poses(&derby.tick(4_300).unwrap()).into_iter().collect();
    let mut moving = 0;
    for msg in messages(&derby.tick(4_400).unwrap()) {
        if let DerbyMessage::VehiclePose(pose) = msg {
            let m = pose.transform_bits.map(f32::from_bits);
            let (x, z) = ((m[12] - 80.0) / 20.0, (m[14] - 190.0) / 20.0);
            let local_y = 2.0 * x + 10.0 * z + 2.0 * x * z;
            assert!((m[13] - local_y).abs() < 0.001);
            assert!(m[4] < 0.0 && m[6] < 0.0, "the chassis banks on both slopes");
            let vy = f32::from_bits(pose.vector_a_bits[1]);
            assert!((vy - (local_y - placed[&pose.key][1]) / 0.1).abs() < 0.001);
            moving += 1;
        }
    }
    assert_eq!(moving, 2, "both opponents were observed on their own grade");
}

#[test]
fn wildwood_advertises_the_road_under_each_car_at_the_bank_transitions() {
    let mut derby = service(DerbyRules { max_drivers: 3, ..DerbyRules::default() },
        Some(NpcDriving { speed_mps: 0.0, ..driving() }));
    let mut rows: serde_json::Value = serde_json::from_str(include_str!("../data/content/derby_rows.json")).unwrap();
    let surface = serde_json::from_value::<osfr_tools::derby::DrivingSurface>(
        rows["driving_surfaces"]["sg_dm_arena"].take()).unwrap();
    derby.set_driving_surface(surface.into()).unwrap();
    // Two moving rival positions from native Wildwood. The placed road is at 6.585 and
    // 2.646 m here, respectively; the old interpolation put both chassis over 2 m too high.
    let roads = [[363.766, 6.705, 223.593], [350.643, 2.766, 263.650]];
    derby.set_npc_vehicles(roads.iter().map(|p| grid_car(*p)).collect()).unwrap();
    run_to_live(&mut derby);
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [365.0, 7.0, 245.0]), 4_200).unwrap();
    let cars = npc_poses(&derby.tick(4_300).unwrap());
    for [x, y, z] in roads {
        let (_, at) = cars.iter().find(|(_, p)| (p[0] - x).abs() < 0.01 && (p[2] - z).abs() < 0.01).unwrap();
        assert!((at[1] - y).abs() < 0.25, "car at ({x}, {z}) floated off the placed road: {at:?}");
    }
}

fn rival_sample(events: &[DerbyAction]) -> VehiclePose {
    messages(events).into_iter().find_map(|m| match m {
        DerbyMessage::VehiclePose(p) if p.key != HUMAN => Some(p), _ => None,
    }).expect("ordinary driven 34/5")
}

#[test]
fn wildwood_lip_preserves_momentum_until_landing_even_if_the_target_turns_away() {
    let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() },
        Some(NpcDriving { pose_interval_ms: 50, ..driving() }));
    let mut rows: serde_json::Value = serde_json::from_str(include_str!("../data/content/derby_rows.json")).unwrap();
    let surface = serde_json::from_value::<osfr_tools::derby::DrivingSurface>(
        rows["driving_surfaces"]["sg_dm_arena"].take()).unwrap();
    derby.set_driving_surface(surface.into()).unwrap();
    // Native 003622Z: crossed (343.59, 6.88, 259.05) heading (-0.31, 0.95).
    // The following 54 ms previously dropped 2 m (-37 m/s) onto the lower lane.
    let h = (-0.313_f32).atan2(0.95);
    let (s, c) = h.sin_cos();
    let mut start = grid_car([353.9, 6.7, 227.7]);
    (start.start_transform_bits[0], start.start_transform_bits[2]) = (c.to_bits(), (-s).to_bits());
    (start.start_transform_bits[8], start.start_transform_bits[10]) = (s.to_bits(), c.to_bits());
    derby.set_npc_vehicles(vec![start]).unwrap();
    run_to_live(&mut derby);
    let mut flight = None::<[f32; 2]>;
    let (mut pitches, mut coast_samples) = (false, 0);
    for now in (4_200..10_000).step_by(50) {
        let goal = if flight.is_some() { [440.0, 6.0, 210.0] } else { [326.0, 4.0, 312.0] };
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
        let p = rival_sample(&derby.tick(now).unwrap());
        let m = p.transform_bits.map(f32::from_bits);
        let [vx, vy, vz, _] = p.vector_a_bits.map(f32::from_bits);
        let w = p.vector_b_bits.map(f32::from_bits);
        pitches |= w[0].hypot(w[2]) > 0.01;
        if flight.is_none() && (261.0..265.5).contains(&m[14]) && m[13] > 5.7 {
            flight = Some([vx, vz]);
        }
        if let Some([launch_x, launch_z]) = flight {
            if m[13] < 4.2 && p.controls_bits[0] != 0 {
                assert!(coast_samples >= 3 && pitches, "missing flight samples or ramp pitch");
                return;
            }
            if m[13] > 4.5 {
                assert_eq!(p.controls_bits, [0; 3], "no throttle, reverse or steering in flight");
                assert_eq!(p.flags[3], 0);
                assert!((vx - launch_x).hypot(vz - launch_z) < 0.2, "turned toward a new target in air");
                assert!(vy > -16.0, "snapped to the lower surface: {vy}");
                coast_samples += 1;
            }
        }
    }
    panic!("rival failed to leave the real ledge and regain traction on its lower road");
}

#[test]
fn an_offset_human_ram_rolls_the_rival_then_it_rights_and_drives_but_a_centered_ram_does_not_flip() {
    for (from, hit, rolls) in [
        ([-7.5, 0.0, 0.0], [-2.5, 0.0, 0.0], false), // centred, solid bump
        ([-6.4, 0.0, 3.7], [-3.5, 0.0, 0.4], false), // 3.52 m: score only
        ([-6.6, 0.0, -2.7], [-1.8, 0.0, 0.9], true), // 60 m/s oblique, crosses solid bumper
    ] {
        let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() },
            Some(NpcDriving { pose_interval_ms: 50, ..driving() }));
        derby.set_npc_vehicles(vec![grid_car([0.0; 3])]).unwrap();
        run_to_live(&mut derby);
        derby.handle_client(HUMAN, &pose_packet(HUMAN, from), 4_200).unwrap();
        let key = rival_sample(&derby.tick(4_200).unwrap()).key;
        derby.handle_client(HUMAN, &pose_packet(HUMAN, hit), 4_300).unwrap();
        let report = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: HUMAN, other: key, impact_bits: 2.0_f32.to_bits(),
        })).unwrap();
        derby.handle_client(HUMAN, &report, 4_300).unwrap();
        assert!(derby.driver(key).unwrap().damage_received > 0, "all three score");
        let (mut inverted, mut recovered, mut angular, mut lifted) = (false, false, false, false);
        for now in (4_350..9_000).step_by(50) {
            derby.handle_client(HUMAN, &pose_packet(HUMAN, [300.0, 0.0, 220.0]), now).unwrap();
            let p = rival_sample(&derby.tick(now).unwrap());
            let m = p.transform_bits.map(f32::from_bits);
            let w = p.vector_b_bits.map(f32::from_bits);
            if now == 4_350 && rolls {
                assert!(m[12] > 0.5, "stopped rival must move away from the incoming bumper");
            }
            angular |= w[0].hypot(w[2]) > 0.1;
            lifted |= m[13] > 0.4;
            if m[5] < -0.25 {
                inverted = true;
                assert_eq!(p.controls_bits, [0; 3], "no wheel inputs while inverted");
            }
            if inverted && m[5] > 0.98 && m[13] < 0.15 && p.controls_bits[0] != 0 { recovered = true; break; }
        }
        assert_eq!((angular, lifted, inverted, recovered), (rolls, rolls, rolls, rolls));
    }
}

#[test]
fn a_lifted_marker_creates_a_supported_car_that_can_drive_without_falling() {
    let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() },
        Some(NpcDriving { pose_interval_ms: 50, ..driving() }));
    derby.set_npc_vehicles(vec![grid_car([0.0, 8.0, 0.0])]).unwrap();
    derby.set_driving_surface(osfr_tools::derby::DrivingSurface { banks: vec![], origin_xz: [-10.0; 2],
        cell_m: 20.0, columns: 2, chassis_y: vec![0.0; 4], barriers: vec![] }.into()).unwrap();
    let placed = messages(&register_grid(&mut derby, &[HUMAN])).into_iter().find_map(|p| match p {
        DerbyMessage::CreateVehicle(v) if v.key != HUMAN => Some(v), _ => None,
    }).unwrap();
    assert_eq!(f32::from_bits(placed.start_transform_bits[13]), 0.0, "34/10 sets the native reset destination");
    count_down(&mut derby, &[HUMAN]);
    for now in (4_200..=4_500).step_by(50) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 0.0, 40.0]), now).unwrap();
        let p = rival_sample(&derby.tick(now).unwrap());
        assert_eq!(f32::from_bits(p.transform_bits[13]), 0.0);
        if now == 4_500 { assert!(f32::from_bits(p.transform_bits[14]) > 0.0); }
    }
}

#[test]
fn a_crowded_legacy_ring_places_each_car_clear_of_both_humans_and_its_neighbours() {
    let rules = DerbyRules::default();
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(NpcDriving { spawn_radius_m: 0.0, ..driving() }));
    // A real human with a key above the NPC namespace occupies the first nominal ring point.
    let second = ParticipantKey(u64::MAX);
    assert!(derby.add_human(second, template()).unwrap());
    run_drivers_to_live(&mut derby, &[HUMAN, second]);
    let neighbour = [START[0] + radius, START[1], START[2]];
    derby.handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200).unwrap();
    derby.handle_client(second, &pose_packet(second, neighbour), 4_200).unwrap();
    let placements = npc_poses(&derby.tick(4_200).unwrap());
    assert!(!placements.is_empty());
    let mut occupied = vec![START, neighbour];
    for (_, at) in placements {
        assert!(occupied.iter().all(|p| gap(*p, at) >= radius - 0.001), "overlapping placement: {at:?}");
        occupied.push(at);
    }
}

#[test]
fn a_rival_carries_the_uphill_tangent_off_a_banked_ramp() {
    let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() },
        Some(NpcDriving { pose_interval_ms: 50, ..driving() }));
    // Same authored grid format as the arenas: 32 m run-up, 12 m at 1:2,
    // crossfall across the lane, then a lower landing. The goal never goes up.
    let chassis_y = (0..=24).flat_map(|row| {
        let rise = if (8..=11).contains(&row) { (row - 8) as f32 * 2.0 } else { 0.0 };
        [rise - 0.2, rise, rise + 0.2]
    }).collect();
    derby.set_driving_surface(osfr_tools::derby::DrivingSurface { banks: vec![], origin_xz: [-4.0, 0.0],
        cell_m: 4.0, columns: 3, chassis_y, barriers: vec![] }.into()).unwrap();
    derby.set_npc_vehicles(vec![grid_car([0.0; 3])]).unwrap();
    run_to_live(&mut derby);
    let mut climbing_in_air = false;
    for now in (4_200..12_000).step_by(50) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 0.0, 110.0]), now).unwrap();
        let p = rival_sample(&derby.tick(now).unwrap());
        let m = p.transform_bits.map(f32::from_bits);
        if m[14] > 44.0 && m[13] > 6.5 && f32::from_bits(p.vector_a_bits[1]) > 1.0 {
            assert!(m[9] > 0.1 && m[1] > 0.005, "lost ramp pitch/bank at takeoff");
            assert_eq!(p.controls_bits, [0; 3]);
            climbing_in_air = true;
        }
        if m[14] > 48.0 && m[13] < 0.3 && p.controls_bits[0] != 0 {
            assert!(climbing_in_air, "lost upwards speed at the ramp edge");
            return;
        }
    }
    panic!("no wheel-supported driving after the ramp landing");
}

#[test]
fn malformed_road_samples_cannot_be_installed() {
    use osfr_tools::derby::DrivingSurface;
    let mut derby = service(DerbyRules::default(), Some(driving()));
    let grid = DrivingSurface {
        banks: vec![],
        origin_xz: [0.0; 2], cell_m: 4.0, columns: 2, chassis_y: vec![0.0; 4],
        barriers: Vec::new(),
    };
    for bad in [
        DrivingSurface { columns: 0, ..grid.clone() },
        DrivingSurface { chassis_y: vec![0.0; 5], ..grid.clone() },
        DrivingSurface { chassis_y: vec![f32::NAN; 4], ..grid.clone() },
        DrivingSurface { barriers: vec![vec![[2.0, 3.0]; 2]], ..grid.clone() },
        DrivingSurface { barriers: vec![vec![[0.0, 0.0], [f32::NAN, 4.0]]], ..grid.clone() },
        DrivingSurface { cell_m: 0.0, ..grid },
    ] {
        assert!(derby.set_driving_surface(bad.into()).is_err());
    }
}

#[test]
fn a_wall_blocks_the_chassis_and_the_ram_but_not_a_later_open_approach() {
    use osfr_tools::derby::DrivingSurface;
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let hp = rules.start_health;
    let mut derby = service(rules, Some(driving()));
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    derby.set_driving_surface(DrivingSurface {
        banks: vec![],
        origin_xz: [-100.0; 2], cell_m: 200.0, columns: 2, chassis_y: vec![6.0; 4],
        barriers: vec![vec![[-100.0, 10.0], [100.0, 10.0]]],
    }.into()).unwrap();
    run_to_live(&mut derby);
    let mut furthest_z = 0.0_f32;
    for ms in (4_200..=14_200).step_by(100) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 10.5]), ms).unwrap();
        for (_, p) in npc_poses(&derby.tick(ms).unwrap()) {
            furthest_z = furthest_z.max(p[2]);
            assert!(p[2] < 10.0, "drove through the rail: {p:?}");
        }
        assert_eq!(derby.driver(HUMAN).unwrap().health, hp, "hit through concrete");
    }
    assert!(furthest_z > 3.0, "rival never attempted the approach");
    for ms in (14_300..=39_300).step_by(100) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [5.0, 6.0, -8.0]), ms).unwrap();
        derby.tick(ms).unwrap();
        if derby.driver(HUMAN).unwrap().health < hp { return; }
    }
    panic!("did not resume a legal attack on the open side");
}

#[test]
fn a_moving_rival_stops_on_the_lethal_hit_and_stays_put_until_its_grid_reset() {
    let mut derby = service(DerbyRules { max_drivers: 2, start_health: 10,
        respawn_delay_ms: 5_000, ..DerbyRules::default() }, Some(driving()));
    let grid = grid_car([0.0, 6.0, 0.0]);
    derby.set_npc_vehicles(vec![grid.clone()]).unwrap();
    run_to_live(&mut derby);
    let pose_in = |events: &[DerbyAction]| messages(events).into_iter().find_map(|m| match m {
        DerbyMessage::VehiclePose(p) if p.key != HUMAN => Some(p), _ => None,
    });
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 7.0]), 4_200).unwrap();
    derby.tick(4_200).unwrap();
    let moving = pose_in(&derby.tick(4_300).unwrap()).unwrap();
    assert!(f32::from_bits(moving.vector_a_bits[2]) > 0.0);
    let ko = derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 3.0]), 4_300).unwrap();
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: HUMAN, other: moving.key, impact_bits: 100.0_f32.to_bits(),
    })).unwrap();
    assert!(derby.handle_client(HUMAN, &hit, 4_300).unwrap().is_empty(), "the later report cannot repeat the swept KO");
    assert_eq!(derby.driver(moving.key).unwrap().health, 0);
    // Finish the pass. Leaving the human at the impact position would occupy the
    // rival's reset column and correctly postpone the native reset cue.
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, -8.0]), 4_600).unwrap();
    let mut last = moving.sequence;
    for events in [ko, derby.tick(5_300).unwrap(), derby.tick(8_200).unwrap()] {
        let held = pose_in(&events).expect("stop on the hit, not just on a later tick");
        assert!(held.sequence > last);
        last = held.sequence;
        assert_eq!(held.transform_bits, moving.transform_bits);
        assert_eq!(held.vector_a_bits[..3], [0; 3]);
        assert_eq!(held.vector_b_bits[..3], [0; 3]);
        assert_eq!(held.controls_bits, [0; 3]);
        assert_eq!(held.flags[3], 0);
    }
    assert!(messages(&derby.tick(8_300).unwrap()).contains(&DerbyMessage::ResetVehicle(moving.key)));
    assert!(pose_in(&derby.tick(8_800).unwrap()).is_none(), "do not pull a teleporting rival back");
    assert_eq!(derby.driver(moving.key).unwrap().health, 0);
    let restored = pose_in(&derby.tick(9_300).unwrap()).unwrap();
    assert_eq!(restored.transform_bits, grid.start_transform_bits);
    assert_eq!(derby.driver(moving.key).unwrap().health, 10);
}

#[test]
fn a_human_hit_lands_on_a_driven_npc_where_it_stands() {
    let mut service = service(DerbyRules { start_health: 10, ..DerbyRules::default() }, Some(driving()));
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    let placed = npc_poses(&service.tick(4_300).unwrap());
    let (npc, position) = placed[0];

    // The human drives to where the server says the NPC stands and reports the contact.
    service.handle_client(HUMAN, &pose_packet(HUMAN, [position[0] - 2.0, position[1], position[2]]), 4_450).unwrap();
    let report = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: HUMAN,
        other: npc,
        impact_bits: 100.0_f32.to_bits(),
    }))
    .unwrap();
    service.handle_client(HUMAN, &report, 4_450).unwrap();
    assert_eq!(
        service.driver(npc).unwrap().health,
        0,
        "the measured approach wrecks the low-health rival"
    );
    assert_eq!(service.driver(HUMAN).unwrap().score, 2);
}

/// (R) A row's goal is read off the driver's own facts: knocking out the named driver the roster
/// fields (slot 1, Erica Diggs 19355) meets a goal that names her and misses one that names
/// someone else; `won` carries it into the quest result, and the knock-out is counted by name.
#[test]
fn a_named_knock_out_meets_the_rows_goal_and_another_name_misses_it() {
    for (required, expected) in [(19_355, true), (19_366, false)] {
        let rules = DerbyRules {
            start_health: 10,
            time_limit_ms: Some(120_000),
            ..DerbyRules::default()
        };
        let mut service = service(rules, Some(driving()));
        service
            .set_npc_drivers(vec![DerbyDriver {
                name_string_id: 19_355,
                model_id: 1_311,
            }])
            .unwrap();
        service
            .set_goal(DerbyGoal {
                named_knockouts: BTreeMap::from([(required, 1)]),
                min_knockouts: Some(1),
                ..DerbyGoal::default()
            })
            .unwrap();
        run_to_live(&mut service);
        service
            .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
            .unwrap();
        let placed = npc_poses(&service.tick(4_300).unwrap());
        let slot_one = npc_keys(&service)[0];
        let (_, position) = placed
            .iter()
            .find(|(key, _)| *key == slot_one)
            .copied()
            .expect("slot 1 is placed");
        service.handle_client(HUMAN, &pose_packet(HUMAN, [position[0] - 2.0, position[1], position[2]]), 4_450).unwrap();
        let report = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: HUMAN,
            other: slot_one,
            impact_bits: 100.0_f32.to_bits(),
        }))
        .unwrap();
        service.handle_client(HUMAN, &report, 4_450).unwrap();
        let human = service.driver(HUMAN).unwrap();
        assert_eq!(human.knockouts_made, 1);
        assert_eq!(human.named_knockouts.get(&19_355), Some(&1));

        service.tick(4_100 + 120_000).unwrap();
        assert_eq!(service.phase(), DerbyPhase::Results);
        let result = service.participant_result(HUMAN).unwrap();
        assert_eq!(result.won, expected, "goal names {required}");
        assert_eq!(result.quest_result().won, expected);
    }
    assert!(
        !DerbyGoal {
            max_placement: Some(9),
            ..DerbyGoal::default()
        }
        .is_valid(),
        "a placement past the results list is refused"
    );
}

#[test]
fn a_bumped_out_human_places_behind_and_reports_the_knock_out() {
    let rules = DerbyRules {
        start_health: 10,
        time_limit_ms: Some(120_000),
        ..DerbyRules::default()
    };
    let mut service = service(rules, Some(driving()));
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    let now = tick_until(&mut service, 4_300, 1_100, |service| {
        service.driver(HUMAN).unwrap().knockouts_taken > 0
    });
    assert!(
        service.driver(HUMAN).unwrap().knockouts_taken > 0,
        "NPC bumps knock a 10 health human out"
    );

    // The clock ends the match; the human never scored, a bumper did.
    service.tick(4_100 + 120_000).unwrap();
    assert!(now < 4_100 + 120_000);
    assert_eq!(service.phase(), DerbyPhase::Results);
    let result = service.participant_result(HUMAN).unwrap();
    assert!(result.knocked_out);
    assert_eq!(result.score, 0);
    assert!(result.placement > 1, "an NPC outscored the human");
    assert!(
        !result
            .quest_result()
            .meets(&osfr_tools::content::MinigameRequirement {
                no_knockout: true,
                ..Default::default()
            })
    );
}

#[test]
fn npcs_fight_each_other_so_an_idle_human_cannot_stay_first() {
    let rules = DerbyRules {
        start_health: 20,
        time_limit_ms: Some(120_000),
        ..DerbyRules::default()
    };
    let mut service = service(rules, Some(driving()));
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    // Idle through the whole clock; the NPCs score on each other.
    let mut now = 4_300;
    while service.phase() == DerbyPhase::Running && now < 130_000 {
        tick_parked(&mut service, now);
        now += 100;
    }
    assert_eq!(service.phase(), DerbyPhase::Results);
    let scored = npc_keys(&service)
        .into_iter()
        .any(|key| service.driver(key).unwrap().score > 0);
    assert!(scored, "no NPC scored in two minutes");
    let result = service.participant_result(HUMAN).unwrap();
    assert!(result.placement > 1, "an idle human is not first");
}

#[test]
fn a_ram_needs_closing_motion_not_just_a_target_inside_the_bumpers() {
    let run = |target_speed: f32| {
        let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
        let mut derby = service(rules, Some(driving()));
        derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
        run_to_live(&mut derby);
        // Give the chassis actual forward momentum before arranging the three contact aspects.
        derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 100.0]), 4_200).unwrap();
        let mut z = 0.0;
        for now in (4_200..=5_300).step_by(100) {
            z = npc_poses(&derby.tick(now).unwrap())[0].1[2];
        }
        let touching = z + 4.1;
        for (now, z) in [(5_350, touching - 0.05 * target_speed), (5_400, touching)] {
            derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, z]), now).unwrap();
        }
        let impulse = messages(&derby.tick(5_400).unwrap()).into_iter().find_map(|msg| match msg {
            DerbyMessage::VehicleHit(hit) if hit.other == HUMAN => Some(f32::from_bits(hit.impact_bits)),
            _ => None,
        });
        (impulse, derby.driver(HUMAN).unwrap().damage_received)
    };
    let (parked, parked_damage) = run(0.0);
    let (oncoming, oncoming_damage) = run(-3.0);
    assert!(oncoming.unwrap() > parked.unwrap() && oncoming_damage > parked_damage);
    assert_eq!(run(driving().speed_mps), (None, 0), "a matching-speed car is not rammed");
}

#[test]
fn a_rival_spends_charge_on_an_accelerating_run_then_recharges() {
    use osfr_tools::derby_gateway::DerbyGateway;
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let gateway = DerbyGateway::load(&data, None).unwrap().unwrap();
    let cars = &gateway.rows()[0].package().npc_vehicles;
    // The two captured motor tunings, not the size of the player's HUD bar: 009d7b50
    // reads native +740/+744 from each variable-length definition. The full 100-unit
    // pulls in retail are ~1.5 s for slot 1 and ~1.75 s for the slower-draining motor.
    for (slot, drain) in [(0, 65.0_f32), (3, 57.0)] {
        let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
        let npc = NpcDriving { pose_interval_ms: 50, speed_mps: 11.05, ..driving() };
        let mut derby = service(rules, Some(npc));
        let car = DerbyVehicleTemplate { definition: cars[slot].definition.clone(),
            ..grid_car([0.0, 6.0, 0.0]) };
        derby.set_npc_vehicles(vec![car]).unwrap();
        run_to_live(&mut derby);
        let mut now = 4_200;
        let mut goal = [0.0, 6.0, 1_000.0];
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
        let key = npc_poses(&derby.tick(now).unwrap())[0].0;
        let mut prior_charge = derby.driver(key).unwrap().boost;
        let (mut burst_ms, mut recharge_ms) = (0, 0);
        let mut spent_again = false;
        let mut carried_bend = false;
        let (mut previous_speed, mut peak) = (0.0_f32, 0.0_f32);
        for dt in [55, 62, 58, 65, 60].into_iter().cycle().take(340) {
            now += dt;
            // First pursue the far, last-known transform without a boost or a contact.
            // Then the same target is refreshed, making that straight a valid boost run.
            if now >= 8_200 {
                derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
            }
            let step = derby.tick(now).unwrap();
            let p = messages(&step).into_iter().find_map(|m| match m {
                DerbyMessage::VehiclePose(p) if p.key == key => Some(p), _ => None,
            }).unwrap();
            let [vx, _, vz, _] = p.vector_a_bits.map(f32::from_bits);
            let speed = vx.hypot(vz);
            let charge = derby.driver(key).unwrap().boost;
            let seconds = dt as f32 / 1_000.0;
            if now < 8_200 {
                assert_eq!(p.flags[3], 0);
                assert!(speed + 0.01 >= previous_speed && speed - previous_speed < 20.0 * seconds);
                if now < 4_800 { assert!(speed < 5.0, "launched at cruise"); }
                if (5_760..5_860).contains(&now) { assert!((5.0..9.0).contains(&speed)); }
                if (6_600..6_700).contains(&now) { assert!((12.0..19.0).contains(&speed)); }
                if now > 7_900 { assert!(speed > 25.0, "stuck in low gear: {speed}"); }
            } else if p.flags[3] != 0 {
                assert!((prior_charge - charge - drain * seconds).abs() < 0.001);
                if recharge_ms != 0 {
                    assert!((5_000..12_000).contains(&recharge_ms), "banked {recharge_ms} ms");
                    spent_again = true;
                    break;
                }
                if burst_ms == 0 {
                    assert!(now < 8_400 && speed > previous_speed + 2.0);
                }
                // Ask for two distinct safe corrections while pulling. Speed really
                // falls on the bend; that alone must not release and re-arm the boost.
                for (when, turn) in [(240, 0.70_f32), (540, -0.60), (900, 0.0)] {
                    if burst_ms < when && burst_ms + dt >= when {
                        let m = p.transform_bits.map(f32::from_bits);
                        let (s, c) = (m[8].atan2(m[10]) + turn).sin_cos();
                        goal = [m[12] + 1000.0 * s, 6.0, m[14] + 1000.0 * c];
                    }
                }
                carried_bend |= burst_ms > 240 && speed + 4.0 < peak;
                peak = peak.max(speed);
                burst_ms += dt;
            } else if burst_ms > 0 {
                assert!((100.0 / drain - burst_ms as f32 / 1_000.0).abs() <= 0.065);
                assert!(peak > 36.0 && (charge - prior_charge - 5.0 * seconds).abs() < 0.001);
                if recharge_ms == 0 { assert!(speed > 35.0, "boost release snapped to cruise"); }
                recharge_ms += dt;
            }
            assert_eq!(derby.driver(HUMAN).unwrap().damage_received, 0);
            previous_speed = speed;
            prior_charge = charge;
        }
        assert!(spent_again, "no second useful run after {recharge_ms} ms");
        assert!(carried_bend, "did not exercise a genuinely speed-limited bend");
    }
}

#[test]
fn a_rival_steers_and_boosts_into_a_short_open_lane_without_crossing_the_car() {
    let npc = NpcDriving { pose_interval_ms: 250, ..driving() };
    let rules = DerbyRules { max_drivers: 2, ..DerbyRules::default() };
    let radius = rules.contact_radius_m;
    let mut derby = service(rules, Some(npc));
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    run_to_live(&mut derby);
    let pose_in = |actions: &[DerbyAction]| messages(actions).into_iter().find_map(|m| match m {
        DerbyMessage::VehiclePose(p) => Some(p), _ => None,
    }).unwrap();
    let at = |p: VehiclePose| [12, 13, 14].map(|i| f32::from_bits(p.transform_bits[i]));
    // Build momentum without spending the tank on an old transform.
    derby.handle_client(HUMAN, &pose_packet(HUMAN, [0.0, 6.0, 1_000.0]), 4_200).unwrap();
    for now in (4_200..8_200).step_by(250) { derby.tick(now).unwrap(); }
    let ready = pose_in(&derby.tick(8_200).unwrap());
    assert_eq!(ready.flags[3], 0);
    let [x, y, z] = at(ready);
    let goal = [x + 0.25 * radius, y, z + 3.1 * radius];
    // Two stationary observations: the arrival from the far site isn't approach velocity.
    for now in [8_400, 8_450] {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
    }
    let pull = pose_in(&derby.tick(8_450).unwrap());
    let charge = derby.driver(pull.key).unwrap().boost;
    assert_ne!(pull.flags[3], 0, "a reachable bumper is a reason to boost, not to coast");
    assert!(f32::from_bits(pull.controls_bits[2]) > 0.0, "steer towards the exposed side");
    assert!(gap(at(pull), goal) > 0.8 * radius);
    assert_eq!(derby.driver(HUMAN).unwrap().damage_received, 0);

    // A last pose above the bumper is not by itself an overpass. If the car
    // was rising through the contact band at the crossing, it still gets hit.
    let mut late = derby.clone();
    let overhead = [goal[0], y + 0.8 * radius + 0.2, goal[2]];
    late.handle_client(HUMAN, &pose_packet(HUMAN, overhead), 8_700).unwrap();
    late.tick(8_700).unwrap();
    assert!(late.driver(HUMAN).unwrap().damage_received > 0);
    let mut airborne = derby.clone();
    // Already clear before the rival arrives; the whole crossing now misses.
    for now in [8_530, 8_600, 8_700] {
        airborne.handle_client(HUMAN, &pose_packet(HUMAN, overhead), now).unwrap();
    }
    let miss = airborne.tick(8_700).unwrap();
    assert!(at(pose_in(&miss))[2] > goal[2], "the horizontal paths must actually cross");
    assert_eq!(airborne.driver(HUMAN).unwrap().damage_received, 0, "no hit across different levels");

    derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), 8_700).unwrap();
    let events = derby.tick(8_700).unwrap();
    let impact_pose = pose_in(&events);
    let end = at(impact_pose);
    assert!(end[2] < goal[2] && (0.5 * radius..=0.8 * radius).contains(&gap(end, goal)));
    assert_ne!(impact_pose.flags[3], 0, "keep pulling until contact");
    assert!(derby.driver(pull.key).unwrap().boost < charge);
    let impulse = messages(&events).into_iter().find_map(|m| match m {
        DerbyMessage::VehicleHit(h) if h.reporter == pull.key && h.other == HUMAN =>
            Some(f32::from_bits(h.impact_bits)),
        _ => None,
    }).expect("hit on the observed bumper, in this step");
    assert!(impulse > npc.bump_impact, "use incoming speed, not the shortened pose displacement");
    assert!(derby.driver(HUMAN).unwrap().damage_received > 0);
}

#[test]
fn a_held_boost_releases_at_a_rail_without_burning_the_remaining_charge() {
    use osfr_tools::derby::DrivingSurface;
    let npc = NpcDriving { pose_interval_ms: 50, ..driving() };
    let mut derby = service(DerbyRules { max_drivers: 2, ..DerbyRules::default() }, Some(npc));
    derby.set_npc_vehicles(vec![grid_car([0.0, 6.0, 0.0])]).unwrap();
    derby.set_driving_surface(DrivingSurface {
        banks: vec![],
        origin_xz: [-200.0; 2], cell_m: 400.0, columns: 2, chassis_y: vec![6.0; 4],
        barriers: vec![vec![[-150.0, 57.0], [150.0, 57.0]]],
    }.into()).unwrap();
    run_to_live(&mut derby);
    let goal = [0.0, 6.0, 200.0];
    let (mut held, mut released) = (false, None);
    let mut last_charge = 0.0;
    for now in (4_200..12_200).step_by(60) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, goal), now).unwrap();
        for p in messages(&derby.tick(now).unwrap()).into_iter().filter_map(|m| match m {
            DerbyMessage::VehiclePose(p) => Some(p), _ => None,
        }) {
            let z = f32::from_bits(p.transform_bits[14]);
            let charge = derby.driver(p.key).unwrap().boost;
            assert!(z < 57.0);
            if p.flags[3] != 0 {
                assert!(released.is_none(), "re-lit the boost while still facing the rail");
                held = true;
                assert!(charge < last_charge);
            } else if held {
                assert!(charge >= last_charge && charge > 5.0, "did not lift before the tank ran out");
                let since = *released.get_or_insert(now);
                if now - since >= 300 { return; }
            }
            last_charge = charge;
        }
    }
    panic!("no charge-backed sprint followed by a sustained brake near the rail");
}

#[test]
fn easy_wildwood_rivals_can_wreck_a_full_health_opponent_without_a_player_hit() {
    use osfr_tools::derby_gateway::DerbyGateway;
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let gateway = DerbyGateway::load(&data, None).unwrap().unwrap();
    for seed in 0..3 {
        assert!(independent_wreck(&gateway, seed), "no independent knockout in grid deal {seed}");
    }
}

fn independent_wreck(gateway: &osfr_tools::derby_gateway::DerbyGateway, seed: u64) -> bool {
    use osfr_tools::{derby_gateway::DerbySeat, power_ups::Rng};
    // The real hosted five-seat Wildwood row, easy speed, authored grid/surface and four-minute clock.
    let room = gateway.host_with_grid_rng(10, &[(2, 4), (6, 10), (10, 21)], &[DerbySeat {
        guid: HUMAN.0, name: String::from("Test Driver"), look: None, next_instance: INSTANCE as u32,
        previous_grid_xz: None,
    }], Rng::seeded(seed)).unwrap();
    let mut derby = room.service().clone();
    let setup = derby.handle_client(HUMAN, &derby_play::register_for(HUMAN), 0).unwrap();
    let grid = setup.iter().filter(|a| a.packet.starts_with(&[34, 0, 10, 0]))
        .find_map(|a| match decode_inner(&a.packet).unwrap() {
        DerbyMessage::CreateVehicle(v) if v.key == HUMAN =>
            Some([12, 13, 14].map(|i| f32::from_bits(v.start_transform_bits[i]))),
        _ => None,
    }).unwrap();
    assert_eq!(Some(grid[1]), derby.road_height_at(grid), "park at the actual 34/10; no synthetic landing");
    count_down(&mut derby, &[HUMAN]);
    let mut hits = BTreeMap::<ParticipantKey, usize>::new();
    for now in (4_150..=244_100).step_by(50) {
        derby.handle_client(HUMAN, &pose_packet(HUMAN, grid), now).unwrap();
        for msg in messages(&derby.tick(now).unwrap()) {
            match msg {
                DerbyMessage::VehicleHit(h) if h.reporter != HUMAN && h.other != HUMAN => {
                    *hits.entry(h.other).or_default() += 1;
                }
                DerbyMessage::Announcer { kind: 2, first, second, .. } if first != HUMAN && second != HUMAN => {
                    assert!(hits[&second] > 1, "a fresh car must not die to its first rival hit");
                    assert_eq!(derby.driver(HUMAN).unwrap().damage_dealt, 0);
                    return true;
                }
                _ => {}
            }
        }
        if derby.phase() != DerbyPhase::Running { break; }
    }
    false
}

#[test]
fn an_npc_reaching_the_score_target_ends_the_match() {
    let rules = DerbyRules {
        start_health: 5,
        score_target: Some(4),
        ..DerbyRules::default()
    };
    let mut service = service(rules, Some(driving()));
    run_to_live(&mut service);
    service
        .handle_client(HUMAN, &pose_packet(HUMAN, START), 4_200)
        .unwrap();
    tick_until(&mut service, 4_300, 3_000, |service| {
        service.phase() != DerbyPhase::Running
    });
    assert_eq!(service.phase(), DerbyPhase::Results);
}

#[test]
fn out_of_bounds_driving_numbers_are_refused() {
    let bad = |edit: fn(&mut NpcDriving)| {
        let mut config = driving();
        edit(&mut config);
        config
    };
    let template = DerbyVehicleTemplate {
        name: Vec::new(),
        definition: Vec::new(),
        start_transform_bits: [0; 16],
        unknown_flag: false,
        unknown_value_bits: 0,
    };
    let mut service = DerbyService::new(
        INSTANCE,
        ROW,
        HUMAN,
        template,
        DerbyRules::default(),
        Vec::new(),
    )
    .unwrap();
    for config in [
        bad(|config| config.pose_interval_ms = 0),
        bad(|config| config.pose_interval_ms = 60_000),
        bad(|config| config.speed_mps = f32::NAN),
        bad(|config| config.speed_mps = 1_000.0),
        bad(|config| config.spawn_radius_m = -1.0),
        bad(|config| config.turn_rate_deg_s = 0.0),
        bad(|config| config.turn_rate_deg_s = f32::NAN),
        bad(|config| config.turn_rate_deg_s = 361.0),
        bad(|config| config.bump_impact = 0.0),
        bad(|config| config.bump_impact = 30_000.0),
        bad(|config| config.bump_interval_ms = 10),
    ] {
        assert!(service.set_npc_driving(Some(config)).is_err(), "{config:?}");
    }
    assert!(service.set_npc_driving(Some(driving())).is_ok());
    assert!(service.set_npc_driving(None).is_ok());
}
