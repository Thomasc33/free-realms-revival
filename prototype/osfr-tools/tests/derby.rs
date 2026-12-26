use std::collections::BTreeMap;

use osfr_tools::{
    content::MinigameRequirement,
    derby::{
        DEMO_DERBY_TYPE_ID, DerbyAction, DerbyConfig, DerbyDriver, DerbyMessage, DerbyPhase, DerbyPickup,
        DerbyPickupBody, DerbyRules, DerbyService, DerbyVehicleTemplate, ParticipantKey,
        PickupKind, PickupSchedule, PickupTurn, SUBTYPE_SPECS, VehicleCreate, VehicleHitReport, VehiclePose, VehicleState,
        decode_inner, encode_inner,
    },
};

const OWNER: ParticipantKey = ParticipantKey(0x1000_0000_0000_0001);
const OTHER: ParticipantKey = ParticipantKey(0x1000_0000_0000_0002);
const INSTANCE: i32 = 44;
const GAME_ROW: i32 = 39;

fn template() -> DerbyVehicleTemplate {
    DerbyVehicleTemplate {
        name: Vec::new(),
        definition: vec![0x11, 0x22, 0x33],
        start_transform_bits: [0; 16],
        unknown_flag: false,
        unknown_value_bits: 0,
    }
}

fn rules() -> DerbyRules {
    DerbyRules {
        max_drivers: 8,
        start_health: 20,
        contact_damage_per_unit: 1.0,
        panel_ratio: 2.0,
        contact_cooldown_ms: 500,
        contact_radius_m: 5.0,
        max_impact: 50.0,
        max_pose_age_ms: 5_000,
        max_damage_per_contact: 100,
        lobby_timeout_ms: 120_000,
        pickup_radius: 3.0,
        health_pickup: 10,
        boost_pickup: 15.0,
        shield_duration_ms: 5_000,
        attack_duration_ms: 5_000,
        ultimate_duration_ms: 5_000,
        attack_multiplier: 2.0,
        ultimate_multiplier: 2.0,
        respawn_delay_ms: 4_000,
        results_duration_ms: 1_000,
        knockout_points: 2,
        leader_knockout_points: 3,
        knockout_point_loss: 1,
        score_target: None,
        time_limit_ms: None,
        config: DerbyConfig {
            value_a_bits: 12.5_f32.to_bits(),
            value_b: 1_234,
        },
    }
}

fn pickup(id: u32, kind: PickupKind, x: f32) -> DerbyPickup {
    DerbyPickup {
        id,
        definition_id: 900 + id,
        kind,
        position_bits: [x.to_bits(), 0.0_f32.to_bits(), 0.0_f32.to_bits(), 0],
        unknown_floats_bits: [0; 2],
        response_parameters_bits: [5.0_f32.to_bits(), 2.0_f32.to_bits(), 0],
    }
}

fn service(driver_keys: &[ParticipantKey], pickups: Vec<DerbyPickup>) -> DerbyService {
    service_with_rules(driver_keys, pickups, rules())
}

fn service_with_rules(
    driver_keys: &[ParticipantKey],
    pickups: Vec<DerbyPickup>,
    rules: DerbyRules,
) -> DerbyService {
    let mut service = DerbyService::new(
        INSTANCE,
        GAME_ROW,
        driver_keys[0],
        template(),
        rules,
        pickups,
    )
    .unwrap();
    for key in driver_keys.iter().copied().skip(1) {
        assert!(service.add_human(key, template()).unwrap());
    }
    service
}

fn request_start(instance_id: i32) -> Vec<u8> {
    let mut packet = vec![39, 0, 5];
    packet.extend(instance_id.to_le_bytes());
    packet.extend((-1_i32).to_le_bytes());
    packet.extend((-1_i32).to_le_bytes());
    packet
}

fn pose(key: ParticipantKey, position: [f32; 3]) -> Vec<u8> {
    encode_inner(&DerbyMessage::VehiclePose(VehiclePose {
        key,
        transform_bits: [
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
        ]
        .map(f32::to_bits),
        vector_a_bits: [0; 4],
        vector_b_bits: [0; 4],
        controls_bits: [0; 3],
        flags: [0; 4],
        sequence: 1,
    }))
    .unwrap()
}

fn approach(derby: &mut DerbyService, key: ParticipantKey, end: [f32; 3], step: [f32; 3], now: u64) {
    let from = std::array::from_fn(|i| end[i] - step[i]);
    derby.handle_client(key, &pose(key, from), now - 100).unwrap();
    derby.handle_client(key, &pose(key, end), now).unwrap();
}

fn messages(actions: &[DerbyAction]) -> Vec<DerbyMessage> {
    actions
        .iter()
        .map(|action| decode_inner(&action.packet).unwrap())
        .collect()
}

fn activate(service: &mut DerbyService, humans: &[ParticipantKey]) -> Vec<DerbyAction> {
    let offer = service.offer_packet().unwrap();
    assert_eq!(&offer[..3], &[39, 0, 16]);
    assert_eq!(i32::from_le_bytes(offer[35..39].try_into().unwrap()), 11);
    let start = service
        .handle_minigame_packet(&request_start(INSTANCE))
        .unwrap();
    assert_eq!(&start[..3], &[39, 0, 17]);

    let mut setup = Vec::new();
    for key in humans {
        let packet = encode_inner(&DerbyMessage::RegisterPlayer {
            key: *key,
            unknown_key: 0,
        })
        .unwrap();
        setup.extend(service.handle_client(*key, &packet, 0).unwrap());
    }
    let sent = messages(&setup);
    assert_eq!(sent.first(), Some(&DerbyMessage::SetConfig(rules().config)));
    assert!(
        sent.iter()
            .any(|message| *message == DerbyMessage::PlayerCount(humans.len() as i32))
    );
    // The motion fixture runs one rival; the full-grid fixtures run up to seven.
    assert!(sent.contains(&DerbyMessage::NpcCount(service.npc_count() as i32)));
    assert!(matches!(sent.last(), Some(DerbyMessage::GameState(3))));
    setup
}

/// L959: each AI car's driver goes right before its car as a named NPC (35/2) standing at the car's
/// start; a human's car never gets one, even when its key's low byte reads as a driver slot; the
/// driver list holds at most the seven AI slots and real ids only.
#[test]
fn ai_drivers_come_as_named_npcs_before_their_cars() {
    let human = ParticipantKey(0x1000_0000_0000_0003);
    let mut service = service(&[human], Vec::new());
    let drivers = |count: i32| {
        (0..count)
            .map(|i| DerbyDriver {
                name_string_id: 19365 + i,
                model_id: 870,
            })
            .collect::<Vec<_>>()
    };
    assert!(service.set_npc_drivers(drivers(8)).is_err(), "more drivers than AI slots");
    let unnamed = vec![DerbyDriver {
        name_string_id: 0,
        model_id: 870,
    }];
    assert!(service.set_npc_drivers(unnamed).is_err());
    service.set_npc_drivers(drivers(7)).unwrap();

    service
        .handle_minigame_packet(&request_start(INSTANCE))
        .unwrap();
    let register = encode_inner(&DerbyMessage::RegisterPlayer {
        key: human,
        unknown_key: 0,
    })
    .unwrap();
    let setup = service.handle_client(human, &register, 0).unwrap();
    let mut named = Vec::new();
    for (index, action) in setup.iter().enumerate() {
        let Ok(DerbyMessage::CreateVehicle(car)) = decode_inner(&action.packet) else {
            continue;
        };
        let before = &setup[index - 1].packet;
        if car.key == human {
            assert!(!before.starts_with(&[35, 0, 2, 0]), "no driver NPC for the human");
            continue;
        }
        let npc = osfr_tools::startup_world::parse_add_npc(before).expect("the driver NPC first");
        assert_eq!(npc.actor_id, car.key.0);
        let start = [12, 13, 14].map(|i| f32::from_bits(car.start_transform_bits[i]));
        assert_eq!(npc.position[..3], start, "it stands at the car's start");
        named.push(npc.name_string_id);
    }
    assert_eq!(named, (19365..19372).collect::<Vec<_>>());
}

fn run_to_live(service: &mut DerbyService, humans: &[ParticipantKey]) {
    activate(service, humans);
    for phase in 3..=8 {
        for key in humans {
            let packet = encode_inner(&DerbyMessage::PlayerPhase { key: *key, phase }).unwrap();
            service.handle_client(*key, &packet, phase as u64).unwrap();
        }
    }
    for count in (0..=4).rev() {
        for key in humans {
            let packet = encode_inner(&DerbyMessage::CountdownStatus { key: *key, count }).unwrap();
            service
                .handle_client(*key, &packet, 100 + (4 - count) as u64 * 1_000)
                .unwrap();
        }
    }
    assert_eq!(service.phase(), DerbyPhase::Running);
}

#[test]
fn all_twenty_client_records_roundtrip_with_reader_widths() {
    let messages = vec![
        DerbyMessage::GameState(3),
        DerbyMessage::PlayerPhase {
            key: OWNER,
            phase: 2,
        },
        DerbyMessage::PlayerCount(1),
        DerbyMessage::NpcCount(7),
        DerbyMessage::VehiclePose(VehiclePose {
            key: OWNER,
            transform_bits: [0; 16],
            vector_a_bits: [0; 4],
            vector_b_bits: [0; 4],
            controls_bits: [0; 3],
            flags: [0; 4],
            sequence: 9,
        }),
        DerbyMessage::RegisterPlayer {
            key: OWNER,
            unknown_key: 12,
        },
        DerbyMessage::CountdownStatus {
            key: OWNER,
            count: 4,
        },
        DerbyMessage::DestroyVehicle(OWNER),
        DerbyMessage::KickVehicle(OWNER),
        DerbyMessage::CreateVehicle(VehicleCreate {
            key: OWNER,
            name: b"npc".to_vec(),
            definition: vec![1, 2, 3, 4, 5],
            start_transform_bits: [0; 16],
            unknown_flag: true,
            unknown_value_bits: 0,
        }),
        DerbyMessage::VehicleState(VehicleState {
            key: OWNER,
            health: 20,
            score: 3,
            knockouts: [4, 5],
            damage_dealt: 6,
            damage_received: 7,
            flags: [0, 1, 0],
            unknown_floats_bits: [0; 4],
        }),
        DerbyMessage::CreatePickup(DerbyPickupBody {
            id: 1,
            definition_id: 901,
            position_bits: [2.0_f32.to_bits(), 0, 0, 0],
            unknown_floats_bits: [0; 2],
        }),
        DerbyMessage::DestroyPickup(1),
        DerbyMessage::PickupHitRequest {
            key: OWNER,
            position_bits: [0; 4],
        },
        DerbyMessage::PickupHitResponse {
            key: OWNER,
            kind: PickupKind::Ultimate as u32,
            parameters_bits: [0; 3],
        },
        DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: OWNER,
            other: OTHER,
            impact_bits: 10.0_f32.to_bits(),
        }),
        DerbyMessage::ItemExpired(3),
        DerbyMessage::ResetVehicle(OWNER),
        DerbyMessage::SetConfig(rules().config),
        DerbyMessage::Announcer {
            kind: 2,
            sub_kind: 0,
            first: OWNER,
            second: OTHER,
        },
    ];
    let expected_payload_lengths = [
        4,
        12,
        4,
        4,
        128,
        16,
        12,
        8,
        8,
        8 + 4 + 3 + 5 + 69,
        51,
        32,
        4,
        24,
        24,
        20,
        4,
        8,
        8,
        24,
    ];
    assert_eq!(SUBTYPE_SPECS.len(), 20);
    assert_eq!(DEMO_DERBY_TYPE_ID, 11);
    for (index, (message, expected_len)) in
        messages.iter().zip(expected_payload_lengths).enumerate()
    {
        let packet = encode_inner(message).unwrap();
        assert_eq!(u16::from_le_bytes([packet[0], packet[1]]), 34);
        assert_eq!(
            u16::from_le_bytes([packet[2], packet[3]]) as usize,
            index + 1
        );
        assert_eq!(packet.len() - 4, expected_len, "subtype {}", index + 1);
        assert_eq!(decode_inner(&packet).unwrap(), *message);
    }
    let unknown = DerbyMessage::Unknown {
        subtype: 99,
        body: vec![9, 8, 7],
    };
    assert_eq!(
        decode_inner(&encode_inner(&unknown).unwrap()).unwrap(),
        unknown
    );
}

/// The client zeroes a car's controls while its health field is 0 (`00af6cb0`), so the last
/// countdown ack must bring every car's health with state 9, or no key drives.
#[test]
fn the_race_start_sends_every_cars_health() {
    let mut derby = service(&[OWNER], Vec::new());
    activate(&mut derby, &[OWNER]);
    for phase in 3..=8 {
        let packet = encode_inner(&DerbyMessage::PlayerPhase { key: OWNER, phase }).unwrap();
        derby.handle_client(OWNER, &packet, phase as u64).unwrap();
    }
    let mut last = Vec::new();
    for count in (0..=4).rev() {
        let packet = encode_inner(&DerbyMessage::CountdownStatus { key: OWNER, count }).unwrap();
        last = derby.handle_client(OWNER, &packet, 100).unwrap();
    }
    let sent = messages(&last);
    assert_eq!(sent.first(), Some(&DerbyMessage::GameState(9)));
    let healthy = sent
        .iter()
        .filter(|message| matches!(message, DerbyMessage::VehicleState(car) if car.health > 0));
    assert_eq!(healthy.count(), 1 + derby.npc_count() as usize, "every car");
}

#[test]
fn solo_offer_registers_npcs_runs_client_gates_through_state_eleven_and_closes_once() {
    let mut derby = service(&[OWNER], Vec::new());
    run_to_live(&mut derby, &[OWNER]);
    assert_eq!(derby.human_count(), 1);
    assert_eq!(derby.npc_count(), 7);

    let final_rows = derby.finish_match(6_000).unwrap();
    let result_messages = messages(&final_rows);
    assert_eq!(result_messages.last(), Some(&DerbyMessage::GameState(10)));
    assert_eq!(
        result_messages
            .iter()
            .filter(|message| matches!(message, DerbyMessage::VehicleState(_)))
            .count(),
        8
    );
    assert_eq!(derby.phase(), DerbyPhase::Results);
    let ack10 = encode_inner(&DerbyMessage::PlayerPhase {
        key: OWNER,
        phase: 10,
    })
    .unwrap();
    assert!(
        derby
            .handle_client(OWNER, &ack10, 6_100)
            .unwrap()
            .is_empty()
    );
    assert!(derby.tick(6_999).unwrap().is_empty());
    let close_ready = derby.tick(7_000).unwrap();
    assert_eq!(messages(&close_ready), vec![DerbyMessage::GameState(11)]);
    assert_eq!(derby.phase(), DerbyPhase::CloseEnabled);

    let close = derby.handle_close(OWNER, &[26, 0, 42, 0]).unwrap();
    assert!(close);
    assert_eq!(derby.phase(), DerbyPhase::Closed);
    let duplicate = derby.handle_close(OWNER, &[26, 0, 42, 0]).unwrap();
    assert!(!duplicate);
}

#[test]
fn contacts_apply_server_damage_knockout_scores_and_four_second_respawn() {
    let mut derby = service(&[OWNER], Vec::new());
    let grid = [33.0, 6.0, -42.0];
    let DerbyMessage::VehiclePose(grid_pose) = decode_inner(&pose(OTHER, grid)).unwrap() else {
        unreachable!()
    };
    let mut car = template();
    car.start_transform_bits = grid_pose.transform_bits;
    derby.add_human(OTHER, car).unwrap();
    run_to_live(&mut derby, &[OWNER, OTHER]);
    approach(&mut derby, OWNER, [0.0; 3], [3.0, 0.0, 0.0], 6_000);
    derby.handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 6_000).unwrap();
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OWNER,
        other: OTHER,
        impact_bits: 25.0_f32.to_bits(),
    }))
    .unwrap();
    let actions = derby.handle_client(OWNER, &hit, 6_000).unwrap();
    let sent = messages(&actions);
    // The reporter simulated the contact; peers need its impulse. Both views need the
    // victim's authoritative health immediately, including the victim's own damage HUD.
    assert!(actions.iter().any(|a| a.packet == hit && a.recipients == [OTHER]));
    for viewer in [OWNER, OTHER] {
        assert!(actions.iter().any(|a| a.recipients.contains(&viewer)
            && matches!(decode_inner(&a.packet).unwrap(), DerbyMessage::VehicleState(state)
                if state.key == OTHER && state.health == 0)));
    }
    let knockouts: Vec<_> = sent
        .iter()
        .filter_map(|message| match message {
            DerbyMessage::Announcer { kind: 2, first, second, .. } => Some((*first, *second)),
            _ => None,
        })
        .collect();
    assert_eq!(knockouts, [(OTHER, OWNER)], "the victim, then who knocked it out (009f39b0)");
    let displayed_damage = |key| {
        sent.iter()
            .find_map(|message| match message {
                DerbyMessage::VehicleState(state) if state.key == key => Some(
                    i64::from(state.damage_dealt) - i64::from(state.damage_received),
                ),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(displayed_damage(OWNER), 25);
    assert_eq!(displayed_damage(OTHER), 0);
    assert_eq!(derby.driver(OWNER).unwrap().score, 2);
    assert_eq!(derby.driver(OTHER).unwrap().health, 0);
    assert!(derby.handle_client(OWNER, &hit, 6_100).unwrap().is_empty());

    // Another driver parked in the drop column: hold the actual native reset, not just the heal.
    let mut blocked = derby.clone();
    blocked.handle_client(OWNER, &pose(OWNER, [grid[0], 2.7, grid[2]]), 9_990).unwrap();
    assert!(blocked.tick(10_000).unwrap().is_empty());
    assert!(blocked.tick(11_000).unwrap().is_empty());
    assert_eq!(blocked.driver(OTHER).unwrap().health, 0);
    blocked.handle_client(OWNER, &pose(OWNER, [0.0; 3]), 11_010).unwrap();
    assert!(messages(&blocked.tick(11_010).unwrap()).contains(&DerbyMessage::ResetVehicle(OTHER)));
    assert_eq!(blocked.driver(OTHER).unwrap().health, 0, "the animation starts on dispatch");
    blocked.tick(12_010).unwrap();
    assert_eq!(blocked.driver_position(OTHER), Some(grid));
    assert_eq!(blocked.driver(OTHER).unwrap().health, 20);

    // Four seconds starts the reset; the five-second local HUD is still counting.
    assert!(derby.tick(9_999).unwrap().is_empty());
    let reset = derby.tick(10_000).unwrap();
    assert!(reset.iter().any(|action| action.recipients.contains(&OTHER)
        && decode_inner(&action.packet).unwrap() == DerbyMessage::ResetVehicle(OTHER)));
    assert_eq!(derby.driver(OTHER).unwrap().health, 0);
    assert!(derby.handle_client(OTHER, &pose(OTHER, [2.0, 0.0, 0.0]), 10_500).unwrap().is_empty(),
        "no stray 34/5 pulls a peer back to the wreck during relocation");
    assert!(derby.tick(10_999).unwrap().is_empty());
    let release = messages(&derby.tick(11_000).unwrap());
    assert!(release.iter().any(|message| matches!(message, DerbyMessage::VehicleState(state)
        if state.key == OTHER && state.health == 20)));
    assert!(!release.contains(&DerbyMessage::ResetVehicle(OTHER)));
    assert_eq!(derby.driver_position(OTHER), Some(grid));
    // A delayed client pose from the wreck can't put the recovered driver back there.
    assert!(derby.handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 11_001).unwrap().is_empty());
    let landed = [grid[0], 2.7, grid[2]];
    derby.handle_client(OTHER, &pose(OTHER, landed), 11_002).unwrap();
    assert_eq!(derby.driver_position(OTHER), Some(landed));
    assert_eq!(derby.driver(OTHER).unwrap().health, 20);
}

#[test]
fn resetting_at_the_wreck_site_rearms_a_new_approach_without_a_departure_packet() {
    let mut derby = service_with_rules(&[OWNER], vec![], DerbyRules { max_drivers: 2, ..rules() });
    let grid = pose(OTHER, [0.0; 3]);
    let DerbyMessage::VehiclePose(start) = decode_inner(&grid).unwrap() else { unreachable!() };
    let mut car = template();
    car.start_transform_bits = start.transform_bits;
    derby.add_human(OTHER, car).unwrap();
    run_to_live(&mut derby, &[OWNER, OTHER]);
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OWNER, other: OTHER, impact_bits: 25.0_f32.to_bits(),
    })).unwrap();
    for now in [6_000, 12_102] {
        derby.handle_client(OTHER, &grid, now - 100).unwrap();
        approach(&mut derby, OWNER, [-1.0, 0.0, 0.0], [3.0, 0.0, 0.0], now);
        derby.handle_client(OWNER, &hit, now).unwrap();
        assert_eq!(derby.driver(OTHER).unwrap().health, 0);
        if now == 6_000 {
            // The last sample ages out inside the bumper, so the reset is allowed
            // but there has been no observed separation to release the old hit.
            assert!(messages(&derby.tick(11_001).unwrap()).contains(&DerbyMessage::ResetVehicle(OTHER)));
            derby.tick(12_001).unwrap();
            assert_eq!(derby.driver(OTHER).unwrap().health, rules().start_health);
        }
    }
    assert_eq!(derby.driver(OWNER).unwrap().knockouts_made, 2);
}

#[test]
fn each_participant_gets_their_own_placement() {
    let mut derby = service(&[OWNER, OTHER], Vec::new());
    run_to_live(&mut derby, &[OWNER, OTHER]);
    approach(&mut derby, OWNER, [0.0; 3], [3.0, 0.0, 0.0], 6_000);
    derby.handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 6_000).unwrap();
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OWNER,
        other: OTHER,
        impact_bits: 25.0_f32.to_bits(),
    }))
    .unwrap();
    derby.handle_client(OWNER, &hit, 6_000).unwrap();
    assert_eq!(derby.driver(OTHER).unwrap().health, 0);
    assert!(
        derby.participant_result(OWNER).is_none(),
        "not finished yet"
    );

    derby.finish_match(7_000).unwrap();
    let owner = derby.participant_result(OWNER).unwrap();
    assert_eq!(owner.score, 2);
    assert_eq!(owner.placement, 1);
    assert!(!owner.knocked_out);
    let other = derby.participant_result(OTHER).unwrap();
    assert_eq!(other.score, 0);
    assert_eq!(other.placement, 2);
    assert!(
        other.knocked_out,
        "the victim's own knock-out is not the reporter's"
    );

    // F854: the quest result is derived from this participant's own row, so the
    // wiring cannot hard-code a clean run. A knocked-out run refuses `no_knockout`
    // and a placement bound it did not reach; the winner meets both.
    let owner_result = owner.quest_result();
    assert_eq!(
        (owner_result.score, owner_result.placement),
        (Some(2), Some(1))
    );
    assert!(!owner_result.knocked_out);
    assert!(owner_result.meets(&MinigameRequirement {
        max_placement: Some(1),
        no_knockout: true,
        ..MinigameRequirement::default()
    }));
    let other_result = other.quest_result();
    assert!(
        other_result.knocked_out,
        "the victim's knock-out must reach the quest result"
    );
    assert!(!other_result.meets(&MinigameRequirement {
        no_knockout: true,
        ..MinigameRequirement::default()
    }));
    assert!(!other_result.meets(&MinigameRequirement {
        max_placement: Some(1),
        ..MinigameRequirement::default()
    }));
    assert!(
        other_result.meets(&MinigameRequirement {
            max_placement: Some(2),
            ..MinigameRequirement::default()
        }),
        "the second place is inside its own bound"
    );

    // Equal scores share the better rank instead of being ordered by damage.
    let mut tied = service(&[OWNER, OTHER], Vec::new());
    run_to_live(&mut tied, &[OWNER, OTHER]);
    tied.finish_match(7_000).unwrap();
    assert_eq!(tied.participant_result(OWNER).unwrap().placement, 1);
    assert_eq!(tied.participant_result(OTHER).unwrap().placement, 1);
}

#[test]
fn a_room_pickup_claim_cannot_extend_reach_or_steal_the_other_drivers_pad() {
    let mut derby = service(&[OWNER, OTHER], vec![
        pickup(1, PickupKind::Shield, 5.0),
        pickup(2, PickupKind::Boost, -2.5),
    ]);
    run_to_live(&mut derby, &[OWNER, OTHER]);
    let claim = |key, x: f32| encode_inner(&DerbyMessage::PickupHitRequest {
        key, position_bits: [x.to_bits(), 0, 0, 0],
    }).unwrap();
    derby.handle_client(OWNER, &pose(OWNER, [0.0; 3]), 6_000).unwrap();
    derby.handle_client(OTHER, &pose(OTHER, [5.0, 0.0, 0.0]), 6_000).unwrap();
    // The report is within 3 m of both the sender and the shield. The car isn't.
    let request = claim(OWNER, 2.5);
    let taken = derby.handle_client(OWNER, &request, 6_010).unwrap();
    assert!(messages(&taken).contains(&DerbyMessage::DestroyPickup(2)));
    assert!(derby.driver(OWNER).unwrap().shield_until_ms.is_none());
    assert!(derby.handle_client(OWNER, &request, 6_020).unwrap().is_empty());
    let shield = derby.handle_client(OTHER, &claim(OTHER, 5.0), 6_030).unwrap();
    assert!(messages(&shield).contains(&DerbyMessage::DestroyPickup(1)));
    assert_eq!(derby.driver(OTHER).unwrap().pickups_taken.get(&PickupKind::Shield), Some(&1));
}

/// Nothing lies out at the start. Spots fill on the schedule, and a taken spot returns as its
/// next turn; two boost tanks each refill the meter rather than adding two lifetime grants.
#[test]
fn a_schedule_lays_out_pickups_after_go_and_refills_them() {
    let created = |actions: &[DerbyAction]| -> Vec<(u32, u32)> {
        (messages(actions).into_iter())
            .filter_map(|message| match message {
                DerbyMessage::CreatePickup(body) => Some((body.id, body.definition_id)),
                _ => None,
            })
            .collect()
    };
    let spots = vec![pickup(1, PickupKind::Boost, 0.0), pickup(2, PickupKind::Boost, 10.0)];
    let mut derby = service(&[OWNER, OTHER], spots);
    let turn = PickupTurn {
        definition_id: 472,
        kind: PickupKind::AttackUp,
        unknown_floats_bits: [0; 2],
    };
    derby.set_pickup_schedule(Some(PickupSchedule {
        first_ms: 1_000,
        gap_ms: 500,
        respawn_ms: 2_000,
        turns: BTreeMap::from([(1, vec![turn])]),
    }));
    run_to_live(&mut derby, &[OWNER, OTHER]);
    let go = 4_100; // the last countdown answer in `run_to_live`
    assert!(created(&derby.tick(go + 999).unwrap()).is_empty(), "nothing yet");
    assert_eq!(created(&derby.tick(go + 1_000).unwrap()), [(1, 901)]);
    assert_eq!(created(&derby.tick(go + 1_500).unwrap()), [(2, 902)]);
    let request = encode_inner(&DerbyMessage::PickupHitRequest {
        key: OWNER,
        position_bits: [0.0_f32.to_bits(), 0, 0, 0],
    })
    .unwrap();
    // A claim names a place, not a pickup id. A distant car cannot take it from its owner.
    derby.handle_client(OWNER, &pose(OWNER, [10.0, 0.0, 0.0]), go + 1_510).unwrap();
    assert!(derby.handle_client(OWNER, &request, go + 1_550).unwrap().is_empty());
    derby.handle_client(OWNER, &pose(OWNER, [0.0, 0.0, 0.0]), go + 1_600).unwrap();
    let taken = derby.handle_client(OWNER, &request, go + 1_700).unwrap();
    let boost = rules().boost_pickup;
    assert!(messages(&taken).iter().any(|message| matches!(
        message,
        DerbyMessage::PickupHitResponse { parameters_bits, .. }
            if parameters_bits[0] == boost.to_bits()
    )));
    derby.handle_client(OWNER, &pose(OWNER, [10.0, 0.0, 0.0]), go + 1_890).unwrap();
    let next = encode_inner(&DerbyMessage::PickupHitRequest {
        key: OWNER, position_bits: [10.0_f32.to_bits(), 0, 0, 0],
    }).unwrap();
    let refill = derby.handle_client(OWNER, &next, go + 1_900).unwrap();
    assert!(messages(&refill).iter().any(|m| matches!(m,
        DerbyMessage::PickupHitResponse { parameters_bits, .. }
            if parameters_bits[0] == boost.to_bits()
    )));
    assert!(created(&derby.tick(go + 3_699).unwrap()).is_empty());
    assert_eq!(created(&derby.tick(go + 3_700).unwrap()), [(1, 472)], "the spot's next turn");
}

#[test]
fn each_powerup_type_applies_once_and_expiry_uses_client_categories() {
    let pickups = vec![
        pickup(1, PickupKind::Health, 0.0),
        pickup(2, PickupKind::Boost, 10.0),
        pickup(3, PickupKind::Shield, 20.0),
        pickup(4, PickupKind::AttackUp, 30.0),
        pickup(5, PickupKind::Ultimate, 40.0),
    ];
    let mut tuning = rules();
    tuning.max_damage_per_contact = 7;
    let mut derby = service_with_rules(&[OWNER, OTHER], pickups, tuning);
    run_to_live(&mut derby, &[OWNER, OTHER]);
    approach(&mut derby, OTHER, [0.0; 3], [3.0, 0.0, 0.0], 6_000);
    derby
        .handle_client(OWNER, &pose(OWNER, [1.0, 0.0, 0.0]), 6_000)
        .unwrap();

    let damage = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OTHER,
        other: OWNER,
        impact_bits: 5.0_f32.to_bits(),
    }))
    .unwrap();
    derby.handle_client(OTHER, &damage, 6_000).unwrap();
    assert_eq!(derby.driver(OWNER).unwrap().health, 15);

    for id in 1..=5 {
        let x = (id as f32 - 1.0) * 10.0;
        let now = 7_000 + u64::from(id) * 1_000;
        let rammer = if id == 4 { OWNER } else { OTHER };
        derby.handle_client(rammer, &pose(rammer, [x - 3.0, 0.0, 0.0]), now - 101).unwrap();
        for key in [OWNER, OTHER] {
            derby.handle_client(key, &pose(key, [x, 0.0, 0.0]), now - 1).unwrap();
        }
        let request = encode_inner(&DerbyMessage::PickupHitRequest {
            key: OWNER,
            position_bits: [x.to_bits(), 0, 0, 0],
        })
        .unwrap();
        let actions = derby.handle_client(OWNER, &request, now).unwrap();
        let sent = messages(&actions);
        assert!(
            sent.iter()
                .any(|message| *message == DerbyMessage::DestroyPickup(id))
        );
        assert!(actions.iter().any(|a| a.recipients == [OWNER] && matches!(
            decode_inner(&a.packet).unwrap(), DerbyMessage::PickupHitResponse { kind, .. } if kind == id
        )));
        if id == 3 {
            derby.handle_client(OTHER, &damage, now + 1).unwrap();
            assert_eq!(derby.driver(OWNER).unwrap().health, 20, "shield blocks a hit");
        } else if id == 4 {
            // Shield is replaced, not stacked. A valid base hit of 5 doubles to 10,
            // then caps at 7; the Attack Up must not make this valid hit vanish.
            assert!(derby.driver(OWNER).unwrap().shield_until_ms.is_none());
            let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
                reporter: OWNER, other: OTHER, impact_bits: 5.0_f32.to_bits(),
            })).unwrap();
            derby.handle_client(OWNER, &hit, now + 1).unwrap();
            assert_eq!(derby.driver(OTHER).unwrap().health, 13);
        }
        assert!(
            derby
                .handle_client(OWNER, &request, now + 2)
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(derby.driver(OWNER).unwrap().health, 20);
    assert!(derby.driver(OWNER).unwrap().boost > 0.0);
    assert!(derby.driver(OWNER).unwrap().shield_until_ms.is_none());
    assert!(derby.driver(OWNER).unwrap().attack_until_ms.is_none());
    assert!(derby.driver(OWNER).unwrap().ultimate_until_ms.is_some());
    // An absorbed contact still reaches the peer as an impact, not as fictitious HP loss.
    let absorbed = derby.handle_client(OTHER, &damage, 12_100).unwrap();
    assert_eq!(absorbed.len(), 1);
    assert_eq!(absorbed[0].packet, damage);
    assert_eq!(absorbed[0].recipients, [OWNER]);
    assert_eq!(derby.driver(OWNER).unwrap().damage_received, 5);
    assert_eq!(derby.driver(OWNER).unwrap().health, 20);
    assert!(derby.handle_client(OTHER, &damage, 12_101).unwrap().is_empty());
    let expired = derby.tick(17_000).unwrap();
    let expiries: Vec<_> = expired.iter().filter_map(|a| match decode_inner(&a.packet).unwrap() {
        DerbyMessage::ItemExpired(kind) => Some((kind, a.recipients.as_slice())),
        _ => None,
    }).collect();
    assert_eq!(expiries, [(5, [OWNER].as_slice())], "expiry has no player key; never broadcast it");
}

#[test]
fn a_driven_rival_collects_only_a_live_pickup_at_its_own_height() {
    let mut high = pickup(2, PickupKind::Ultimate, 12.0);
    high.position_bits[1] = 20.0_f32.to_bits();
    let mut tuning = rules();
    tuning.max_drivers = 2;
    let mut derby = service_with_rules(&[OWNER], vec![pickup(1, PickupKind::Shield, 12.0), high], tuning);
    derby.set_npc_driving(Some(osfr_tools::derby::NpcDriving {
        pose_interval_ms: 100, speed_mps: 10.0, turn_rate_deg_s: 90.0, spawn_radius_m: 12.0,
        bump_impact: 1.0, bump_interval_ms: 1_000, human_chasers: 1,
    })).unwrap();
    run_to_live(&mut derby, &[OWNER]);
    derby.handle_client(OWNER, &pose(OWNER, [0.0; 3]), 4_990).unwrap();
    let taken = messages(&derby.tick(5_000).unwrap());
    let rival = taken.iter().find_map(|m| match m {
        DerbyMessage::Announcer { kind: 0, sub_kind: 3, first, .. } => Some(*first),
        _ => None,
    }).expect("the rival drove over the shield");
    assert_ne!(rival, OWNER);
    assert!(taken.contains(&DerbyMessage::DestroyPickup(1)));
    assert!(!taken.contains(&DerbyMessage::DestroyPickup(2)));
    assert!(!taken.iter().any(|m| matches!(m, DerbyMessage::PickupHitResponse { .. })));
    assert!(derby.driver(rival).unwrap().shield_until_ms.is_some());
    assert!(!messages(&derby.tick(5_100).unwrap()).contains(&DerbyMessage::DestroyPickup(1)));
    assert_eq!(derby.driver(rival).unwrap().pickups_taken[&PickupKind::Shield], 1);
}

#[test]
fn contacts_require_fresh_nearby_poses_and_a_bounded_impact() {
    let mut derby = service(&[OWNER, OTHER], Vec::new());
    run_to_live(&mut derby, &[OWNER, OTHER]);
    let hit = |impact: f32| {
        encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: OWNER,
            other: OTHER,
            impact_bits: impact.to_bits(),
        }))
        .unwrap()
    };

    // Both live poses are required, not just the target from a creation record.
    assert!(
        derby
            .handle_client(OWNER, &hit(5.0), 5_000)
            .unwrap()
            .is_empty()
    );
    assert_eq!(derby.driver(OTHER).unwrap().health, 20);
    derby
        .handle_client(OWNER, &pose(OWNER, [0.0, 0.0, 0.0]), 5_000)
        .unwrap();
    assert!(
        derby
            .handle_client(OWNER, &hit(5.0), 5_001)
            .unwrap()
            .is_empty()
    );

    // A real pair of poses must still describe a plausible contact.
    derby
        .handle_client(OTHER, &pose(OTHER, [50.0, 0.0, 0.0]), 5_000)
        .unwrap();
    assert!(
        derby
            .handle_client(OWNER, &hit(5.0), 5_001)
            .unwrap()
            .is_empty()
    );
    derby
        .handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 5_001)
        .unwrap();
    assert!(
        derby
            .handle_client(OWNER, &hit(50.1), 5_002)
            .unwrap()
            .is_empty()
    );
    assert!(
        derby
            .handle_client(OWNER, &hit(5.0), 12_000)
            .unwrap()
            .is_empty()
    );
    approach(&mut derby, OWNER, [0.0; 3], [3.0, 0.0, 0.0], 12_001);
    derby
        .handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 12_001)
        .unwrap();

    let accepted = derby.handle_client(OWNER, &hit(5.0), 12_002).unwrap();
    assert!(
        messages(&accepted).iter().any(
            |message| matches!(message, DerbyMessage::VehicleState(state) if state.key == OTHER && state.health == 15)
        )
    );
}

#[test]
fn bumper_side_and_rear_use_the_victims_facing_and_cap_valid_hits() {
    let mut bounded = rules();
    bounded.max_damage_per_contact = 8;
    let mut derby = service_with_rules(&[OWNER, OTHER], vec![], bounded);
    run_to_live(&mut derby, &[OWNER, OTHER]);
    // Victim faces +X, not the fixture's usual +Z.
    let DerbyMessage::VehiclePose(mut target) = decode_inner(&pose(OTHER, [0.0; 3])).unwrap() else {
        unreachable!()
    };
    target.transform_bits[0] = 0;
    target.transform_bits[2] = (-1.0f32).to_bits();
    target.transform_bits[8] = 1.0f32.to_bits();
    target.transform_bits[10] = 0;
    derby.handle_client(OTHER, &encode_inner(&DerbyMessage::VehiclePose(target)).unwrap(), 5_000).unwrap();
    for (position, expected_loss) in [([2.0, 0.0, 0.0], 3), ([0.0, 0.0, 2.0], 6),
                                      ([-2.0, 0.0, 0.0], 8), ([0.0; 3], 6)] {
        let mut bout = derby.clone();
        let step = if position[0] > 0.0 { [-3.0, 0.0, 0.0] } else if position[0] < 0.0 { [3.0, 0.0, 0.0] }
            else { [0.0, 0.0, -3.0] };
        approach(&mut bout, OWNER, position, step, 5_000);
        let hit = DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: OWNER, other: OTHER, impact_bits: 6.0f32.to_bits(),
        });
        bout.handle_client(OWNER, &encode_inner(&hit).unwrap(), 5_001).unwrap();
        assert_eq!(bout.driver(OTHER).unwrap().health, 20 - expected_loss);
    }
}

#[test]
fn refused_contact_does_not_consume_the_pair_cooldown() {
    let mut bounded = rules();
    bounded.max_damage_per_contact = 5;
    let mut derby = service_with_rules(&[OWNER, OTHER], Vec::new(), bounded);
    run_to_live(&mut derby, &[OWNER, OTHER]);
    approach(&mut derby, OWNER, [0.0; 3], [3.0, 0.0, 0.0], 5_000);
    derby
        .handle_client(OTHER, &pose(OTHER, [1.0, 0.0, 0.0]), 5_000)
        .unwrap();
    let hit = |impact: f32| {
        encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: OWNER,
            other: OTHER,
            impact_bits: impact.to_bits(),
        }))
        .unwrap()
    };

    assert!(
        derby
            .handle_client(OWNER, &hit(10.0), 5_100)
            .unwrap()
            .is_empty()
    );
    assert_eq!(derby.driver(OTHER).unwrap().health, 20);
    let accepted = derby.handle_client(OWNER, &hit(5.0), 5_200).unwrap();
    assert_eq!(derby.driver(OTHER).unwrap().health, 15);
    assert!(
        messages(&accepted).iter().any(
            |message| matches!(message, DerbyMessage::VehicleState(state) if state.key == OTHER)
        )
    );
}

/// First AI car is placed at x=12, then takes one 200 ms step towards x=0.
fn sampled_contact_match(speed: f32, height: f32) -> (DerbyService, ParticipantKey, Vec<u8>) {
    let mut short = rules();
    short.max_drivers = 2;
    short.respawn_delay_ms = 5;
    short.contact_cooldown_ms = 2;
    let mut derby = service_with_rules(&[OWNER], vec![], short);
    // Supply a real grid slot for the first driver so its eventual recovery has an authored pose.
    let mut lead_car = template();
    lead_car.start_transform_bits = [
        0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0,
        -1.0, 0.0, 0.0, 0.0, 12.0, 0.0, 0.0, 1.0,
    ].map(f32::to_bits);
    derby.set_npc_vehicles(vec![lead_car]).unwrap();
    derby.set_npc_driving(Some(osfr_tools::derby::NpcDriving {
        pose_interval_ms: 100, speed_mps: speed, spawn_radius_m: 12.0,
        turn_rate_deg_s: 90.0,
        bump_impact: 6.0, bump_interval_ms: 500, human_chasers: 1,
    })).unwrap();
    run_to_live(&mut derby, &[OWNER]);
    derby.handle_client(OWNER, &pose(OWNER, [0.0; 3]), 4_990).unwrap();
    let placed = derby.tick(5_000).unwrap();
    let target = messages(&placed).into_iter().find_map(|message| match message {
        DerbyMessage::VehiclePose(p) if f32::from_bits(p.transform_bits[12]) > 11.9 => Some(p.key),
        _ => None,
    }).expect("the first ring car");
    derby.handle_client(OWNER, &pose(OWNER, [0.0, height, 0.0]), 5_020).unwrap();
    derby.tick(5_200).unwrap();
    let hit = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OWNER, other: target, impact_bits: 5.0_f32.to_bits(),
    })).unwrap();
    (derby, target, hit)
}

#[test]
fn reports_between_ai_steps_credit_only_recent_directed_motion() {
    let (mut derby, target, hit) = sampled_contact_match(12.5, 0.0);
    // Let the motor build real speed while the reporter remains silent at the origin.
    // Use the two actual relayed transforms, not a presumed top-gear step from rest.
    let sample = |bout: &mut DerbyService, time| messages(&bout.tick(time).unwrap())
        .into_iter().find_map(|m| match m {
            DerbyMessage::VehiclePose(p) if p.key == target =>
                Some([12, 14].map(|i| f32::from_bits(p.transform_bits[i]))),
            _ => None,
        }).unwrap();
    let mut now = 5_300;
    let mut before = sample(&mut derby, now);
    let (at, dx, dz) = loop {
        now += 200;
        assert!(now < 8_000, "rival never approached the parked reporter");
        let at = sample(&mut derby, now);
        let (dx, dz) = (at[0] - before[0], at[1] - before[1]);
        if at[0].hypot(at[1]) > 7.5 && (at[0] + dx).hypot(at[1] + dz) <= 7.5 {
            break (at, dx, dz);
        }
        before = at;
    };
    let travel = dx.hypot(dz);
    assert!((0.8..5.0).contains(&travel), "expected a genuine, projectable moving step");
    let (sx, sz) = (dx / travel, dz / travel);
    let ahead = [at[0] + dx + sx * 7.0, 0.0, at[1] + dz + sz * 7.0];
    let beside = [at[0] - sz * 8.0, 0.0, at[1] + sx * 8.0];
    let mut silent = derby.clone();
    silent.handle_client(OWNER, &hit, now + 200).unwrap();
    assert_eq!(silent.driver(target).unwrap().health, 20, "reporter stopped sending poses");
    // Both points miss the current transform; only the one ahead intersects the next sample.
    let mut charging = derby.clone();
    derby.handle_client(OWNER, &pose(OWNER, beside), now + 199).unwrap();
    derby.handle_client(OWNER, &hit, now + 200).unwrap();
    assert_eq!(derby.driver(target).unwrap().health, 20);
    let mut jumped = derby.clone();
    jumped.set_pose_guard(60.0, 2_000);
    jumped.handle_client(OWNER, &pose(OWNER, ahead), now + 200).unwrap();
    jumped.handle_client(OWNER, &hit, now + 200).unwrap();
    assert_eq!(jumped.driver(target).unwrap().health, 20, "a pose jump cannot claim AI motion");
    let mut late = derby.clone();
    late.handle_client(OWNER, &pose(OWNER, ahead), now + 499).unwrap();
    late.handle_client(OWNER, &hit, now + 500).unwrap();
    assert_eq!(late.driver(target).unwrap().health, 20, "old AI velocity is not a contact");
    approach(&mut charging, OWNER, ahead, [-3.0 * sx, 0.0, -3.0 * sz], now + 200);
    charging.handle_client(OWNER, &hit, now + 200).unwrap();
    charging.handle_client(OWNER, &hit, now + 201).unwrap();
    assert_eq!(charging.driver(target).unwrap().health, 15, "one incoming impact, not two");

    let (mut parked, target, hit) = sampled_contact_match(0.0, 0.0);
    parked.handle_client(OWNER, &pose(OWNER, [4.0, 0.0, 0.0]), 5_399).unwrap();
    parked.handle_client(OWNER, &hit, 5_400).unwrap();
    assert_eq!(parked.driver(target).unwrap().health, 20, "no slack for a parked near miss");
}

#[test]
fn previous_ai_position_does_not_bridge_a_height_snap_or_respawn() {
    let (mut derby, target, _) = sampled_contact_match(12.5, 0.0);
    let knockout = encode_inner(&DerbyMessage::VehicleHit(VehicleHitReport {
        reporter: OWNER, other: target, impact_bits: 20.0_f32.to_bits(),
    })).unwrap();
    // The previous pose at x=12 is close enough; the current x=9.5 is not.
    approach(&mut derby, OWNER, [19.0, 0.0, 0.0], [-3.0, 0.0, 0.0], 5_201);
    derby.handle_client(OWNER, &knockout, 5_201).unwrap();
    assert_eq!(derby.driver(target).unwrap().health, 0);
    let reset = messages(&derby.tick(5_206).unwrap());
    assert!(reset.contains(&DerbyMessage::ResetVehicle(target)));
    assert_eq!(derby.driver(target).unwrap().health, 0);
    let released = messages(&derby.tick(6_206).unwrap());
    assert!(released.iter().any(|message| matches!(message, DerbyMessage::VehiclePose(p)
        if p.key == target && p.transform_bits[12] == 12.0f32.to_bits()
            && p.transform_bits[2] == 1.0f32.to_bits() && p.vector_a_bits == [0; 4])));
    // This point touches the pre-wreck path at 9.5, not the restored slot at 12.
    derby.handle_client(OWNER, &pose(OWNER, [4.0, 0.0, 0.0]), 6_207).unwrap();
    derby.handle_client(OWNER, &knockout, 6_207).unwrap();
    assert_eq!(derby.driver(target).unwrap().health, 20, "the pre-wreck path is gone");

    let (mut snapped, target, hit) = sampled_contact_match(12.5, 20.0);
    // A human's jump no longer moves the AI. Neither its preceding nor projected
    // position can credit a report made at the human's airborne height.
    snapped.handle_client(OWNER, &pose(OWNER, [19.0, 20.0, 0.0]), 5_201).unwrap();
    snapped.handle_client(OWNER, &hit, 5_201).unwrap();
    assert_eq!(snapped.driver(target).unwrap().health, 20, "no cross-height ram");
}

#[test]
fn pose_is_relayed_only_to_other_humans_and_disconnect_aborts_empty_match() {
    let mut derby = service(&[OWNER, OTHER], Vec::new());
    run_to_live(&mut derby, &[OWNER, OTHER]);
    let pose = DerbyMessage::VehiclePose(VehiclePose {
        key: OWNER,
        transform_bits: [1; 16],
        vector_a_bits: [2; 4],
        vector_b_bits: [3; 4],
        controls_bits: [4; 3],
        flags: [0, 1, 0, 0],
        sequence: 10,
    });
    let packet = encode_inner(&pose).unwrap();
    let relay = derby.handle_client(OWNER, &packet, 6_000).unwrap();
    assert_eq!(relay.len(), 1);
    assert_eq!(relay[0].recipients, vec![OTHER]);
    assert_eq!(decode_inner(&relay[0].packet).unwrap(), pose);

    let removed = derby.disconnect(OWNER).unwrap();
    assert!(messages(&removed).contains(&DerbyMessage::DestroyVehicle(OWNER)));
    assert_eq!(derby.phase(), DerbyPhase::Running);
    derby.disconnect(OTHER).unwrap();
    assert_eq!(derby.phase(), DerbyPhase::Aborted);
    assert!(derby.finish_match(9_000).unwrap().is_empty());
}
