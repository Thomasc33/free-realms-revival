//! Drive each quest's own arena through the native entry, collision, pickup and close paths.
use super::*;
use derby_play::{countdown_for, phase_for, register_for, start_request};
use npc_quest_chain::{coins, counts};
use osfr_tools::derby::{DerbyMessage, DerbyPhase, ParticipantKey, VehiclePose, decode_inner, encode_inner};

pub(super) fn route(q: &RawQuest) -> bool {
    q.objectives.iter().any(|o| o["kind"] == "finish_minigame"
        && matches!(o["minigame_id"].as_u64(), Some(39..=41 | 289 | 290 | 603..=627)))
}

#[test]
fn derby_orders_need_their_own_finish_and_hand_in() {
    let fixture = gathering::fixture();
    for file in ["derby_entry.json", "derby_gates.json", "derby_rows.json", "derby_minigames.json"] {
        fixture.copy_content(file);
    }
    std::fs::copy(content_dir().with_file_name("release").join("profiles.json"),
        fixture.path().join("profiles.json")).unwrap();
    check_records(fixture, "Demo Derby", route);
}

#[test]
fn derby_order_placement_and_named_opponent_boundaries() {
    let hosted = osfr_tools::derby_gateway::DerbyGateway::load(&content_dir(), None).unwrap().unwrap();
    let goal = |id| hosted.rows().iter().find(|row| row.game_id() == id).unwrap().package().goal.as_ref().unwrap();
    let mut driver = osfr_tools::derby::DerbyDriverState {
        key: ParticipantKey(CHARACTER), human: true, connected: true, health: 100, score: 20,
        damage_dealt: 0, damage_received: 0, knockouts_made: 10, knockouts_taken: 3, boost: 0.,
        shield_until_ms: None, attack_until_ms: None, ultimate_until_ms: None,
        named_knockouts: BTreeMap::new(), pickups_taken: BTreeMap::new(),
    };
    assert!(goal(603).met(&driver, 4));
    assert!(!goal(603).met(&driver, 5));
    assert!(goal(618).met(&driver, 1));
    assert!(!goal(618).met(&driver, 2));
    driver.knockouts_taken = 4;
    assert!(!goal(618).met(&driver, 1));
    for name in [394250, 394512, 394513, 394514, 394516, 394515, 394511] {
        assert!(!goal(610).met(&driver, 1));
        driver.named_knockouts.insert(name, 1);
    }
    assert!(goal(610).met(&driver, 1));
}

impl Client {
    pub(super) fn derby_order(&mut self, q: &RawQuest, index: usize) {
        let row = q.objectives[index]["minigame_id"].as_i64().unwrap() as i32;
        let wins = if row == 603 { 3 } else { 1 };
        assert_eq!(q.objectives[index]["count"], wins);
        // Crash offers Taking the Wheel before Routine Maintenance. Leave the
        // former open and use the journal to choose which match to enter.
        let mut select = vec![47, 0, 12];
        select.extend(q.id.to_le_bytes());
        self.send(select).unwrap();
        let (origin, gate) = shipped().giver(CHARACTER, 9_000_000_289).unwrap();
        let key = ParticipantKey(CHARACTER);
        // Arena Revenge: six different KOs, even with a high score, aren't all seven.
        for n in u32::from(row != 610)..=wins {
            self.at = origin.clone();
            let opened = if matches!(row, 289 | 40) {
                let mut play = vec![167, 0, 1, 2];
                play.extend(if row == 289 { 1047_u32 } else { 67 }.to_le_bytes());
                play.extend([0; 4]);
                self.send(play).unwrap()
            } else {
                let menu = self.send(npc_interact(gate)).unwrap();
                self.send(npc_select(gate, menu_option(&menu, 3053))).unwrap()
            };
            let scene = opened.scene_zoning.unwrap_or_else(|| panic!("quest {} row {row}: no arena", q.id));
            assert_eq!(scene.scene, match row {
                40 | 612 | 615 | 616 | 627 => "sh_dm_arena", 622..=624 => "bw_dm_arena", _ => "sg_dm_arena",
            });
            self.at.zone_id = scene.id.try_into().unwrap();
            self.now += 50;
            let loaded = self.game.initialize_world(&self.at, self.now).unwrap();
            let offer = loaded.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).expect("arena offer");
            assert_eq!(offer[11..15], row.to_le_bytes(), "quest {}", q.id);
            let id = i32::from_le_bytes(offer[3..7].try_into().unwrap());
            self.send(start_request(id)).unwrap();
            let grid = self.send(register_for(key)).unwrap();
            let mut cars = Vec::new();
            for pair in grid.replies.windows(2) {
                if let Ok(DerbyMessage::CreateVehicle(car)) = decode_inner(&pair[1])
                    && car.key != key
                {
                    let npc = osfr_tools::startup_world::parse_add_npc(&pair[0]).unwrap();
                    assert_eq!(npc.actor_id, car.key.0);
                    cars.push((npc.name_string_id, car.key));
                }
            }
            assert_eq!(cars.len(), 7, "row {row}");
            for phase in 3..=8 { self.send(phase_for(key, phase)).unwrap(); }
            for count in (0..=4).rev() { self.send(countdown_for(key, count)).unwrap(); }
            assert_eq!(self.game.derby_phase(), Some(DerbyPhase::Running));
            let started = self.now;
            let wallet = coins(&self.game);
            if matches!(row, 607 | 620 | 622) { self.collect_derby_powers(row, key); }
            let target = match row { 608 => Some(19366), 612 => Some(19355), 621 => Some(394257), _ => None };
            if let Some(name) = target {
                cars.sort_by_key(|(driver, _)| *driver != name);
                assert_eq!(cars[0].0, name);
            }
            let contacts = match row {
                289 | 40 | 620 => 0,
                610 if n == 0 => 6,
                608 => 8, 612 | 621 => 15,
                625 => 12, 617 => 10, 619 => 8,
                _ => 7,
            };
            for (turn, &(_, car)) in cars.iter().cycle().take(contacts).enumerate() {
                if turn > 0 && turn % cars.len() == 0 {
                    for wait in [6_000, 1_000] {
                        self.now += wait;
                        self.game.tick(&self.at, self.now).unwrap();
                    }
                }
                let at = self.game.derby_driver_position(car).unwrap();
                derby_play::ram_to_ko(key, car, at, &mut self.now, 0, |packet, now| match packet {
                    Some(p) => self.game.handle_in_world(p, &self.at, now).unwrap(),
                    None => self.game.tick(&self.at, now).unwrap(),
                }, |out| &out.replies);
            }
            assert!(self.now < started + 240_000);
            assert_eq!(counts(&self.game, q.id)[index], n.saturating_sub(1), "before results");
            self.now = started + 240_001;
            self.game.tick(&self.at, self.now).unwrap();
            assert_eq!(self.game.derby_phase(), Some(DerbyPhase::Results));
            assert_eq!(counts(&self.game, q.id)[index], n, "quest {} row {row}: {contacts} KOs", q.id);
            self.now += 10_000;
            self.game.tick(&self.at, self.now).unwrap();
            let close = self.send(vec![26, 0, 42, 0]).unwrap();
            assert!(close.scene_zoning.is_some() && !self.game.derby_active());
            self.at = origin.clone();
            assert_eq!(coins(&self.game), wallet + 25, "row {row} match payout");
            println!("quest {} row {row} {}: {contacts} KOs, {n}/{wins}", q.id, scene.scene);
        }
    }

    fn collect_derby_powers(&mut self, row: i32, key: ParticipantKey) {
        let mut taken = [0; 6];
        // Four live positions; taking a power rotates its replacement after 20 s.
        // Use the announced coordinates, not a guessed arena or a client count.
        for wave in 0..7 {
            self.now += if wave == 0 { 28_000 } else { 20_100 };
            let updates = self.game.tick(&self.at, self.now).unwrap();
            for p in updates.replies {
                let Ok(DerbyMessage::CreatePickup(power)) = decode_inner(&p) else { continue };
                let [x, y, z, _] = power.position_bits.map(f32::from_bits);
                self.now += 2_000;
                let pose = VehiclePose {
                    key, transform_bits: [1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0., x,y,z,1.].map(f32::to_bits),
                    vector_a_bits: [0; 4], vector_b_bits: [0; 4], controls_bits: [0; 3],
                    flags: [0; 4], sequence: self.now,
                };
                self.send(encode_inner(&DerbyMessage::VehiclePose(pose)).unwrap()).unwrap();
                let hit = self.send(encode_inner(&DerbyMessage::PickupHitRequest {
                    key, position_bits: power.position_bits,
                }).unwrap()).unwrap();
                for reply in hit.replies {
                    if let Ok(DerbyMessage::PickupHitResponse { kind, .. }) = decode_inner(&reply) {
                        taken[kind as usize] += 1;
                    }
                }
                if match row {
                    607 => taken[1] >= 4, 620 => taken[1..].iter().all(|&n| n > 0),
                    622 => taken[4] >= 4, _ => unreachable!(),
                } {
                    println!("row {row}: collected {taken:?}");
                    return;
                }
            }
        }
        panic!("row {row}: insufficient pickup rotation: {taken:?}");
    }
}
