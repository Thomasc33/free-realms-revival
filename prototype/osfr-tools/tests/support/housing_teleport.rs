use super::*;
use osfr_tools::housing_service::creative::selector;

#[path = "../common/gateway_packets.rs"]
#[allow(dead_code)]
mod packets;

fn pad(selection: u32, x: f32, y: f32) -> Vec<u8> {
    let mut packet = place(selection);
    packet[8..12].copy_from_slice(&x.to_le_bytes());
    packet[12..16].copy_from_slice(&y.to_le_bytes());
    packet[24..28].copy_from_slice(&std::f32::consts::FRAC_PI_2.to_le_bytes());
    packet
}

fn click(fixture: &SavedFixture) -> Vec<u8> {
    packets::interact(fixture_actor_guid(fixture.fixture_guid))
}

fn install(game: &mut Gameplay, list: &FixtureItemList, item: i32, positions: &[(f32, f32)]) {
    let selection = selector_of(list, item);
    game.handle_in_world(&ask(selection), &character(), 5_000).unwrap();
    for &(x, y) in positions {
        let placed = game.handle_in_world(&pad(selection, x, y), &character(), 6_000).unwrap();
        assert!(placed.changed);
    }
}

#[test]
fn walking_uses_the_pair_once_and_rebases_movement_without_changing_the_return_pose() {
    let content = Content::with_catalog(true);
    let mut gateway = world_gateway(&content);
    let world = gateway.state().clone();
    let house = starter_record(&gateway_grant(&mut gateway, 11_000).records).instance_guid;
    let selection = selector(10358).unwrap();
    let step = |x, y| wrap(&packets::move_to(world.guid, [x, y, -30.0]));
    for packet in [
        enter(house), vec![13, 0], vec![10, 0], edit(true), ask(selection),
        pad(selection, 88.0, 0.0), pad(selection, 120.0, 1.0),
    ] {
        gateway.handle_at(&wrap(&packet), 12_000).unwrap();
    }
    gateway.handle_at(&step(88.0, 0.0), 13_000).unwrap();
    assert_eq!(gateway.state().position, [88.0, 0.0, -30.0], "editing");
    gateway.handle_at(&wrap(&edit(false)), 14_000).unwrap();
    let lot = gateway.gameplay().unwrap().own_house_lot(house).unwrap();
    let source = lot.fixtures.iter().find(|f| f.transform.position[0] == 88.0).unwrap();
    use osfr_tools::movement::StaffMotion;
    for motion in [StaffMotion::Held, StaffMotion::Driven] {
        assert!(gateway.set_staff_motion(Some(motion)));
        gateway.handle_at(&step(89.0, 0.0), 14_100).unwrap();
        gateway.handle_at(&wrap(&click(source)), 14_200).unwrap();
        assert_eq!(gateway.state().position, [88.0, 0.0, -30.0]);
        assert_eq!(gateway.staff_motion(), Some(motion));
        assert!(gateway.set_staff_motion(None));
    }
    let out = gateway.handle_at(&step(88.0, 0.0), 15_000).unwrap();
    let arrival = [120.0, 1.5, -30.0];
    assert_eq!(gateway.state().position, arrival);
    assert!((gateway.state().rotation[0] - 1.0).abs() < 1e-5);
    assert!(out.state_changed && !out.began_zoning);
    assert_eq!(gateway.visiting_house(), Some(house));
    let location = osfr_tools::dev_teleport::location_packet(arrival, gateway.state().rotation);
    assert!(out.replies.iter().any(|p| packets::body(p) == location.as_slice()));
    // A stale report from the other end must not move us back. Confirm arrival, then stand
    // on the pad beyond any short cooldown: neither report may bounce the player.
    for (time, x, y) in [(15_001, 88.0, 0.0), (15_010, 120.0, 1.5), (18_000, 120.0, 1.5)] {
        gateway.handle_at(&step(x, y), time).unwrap();
        assert_eq!(gateway.state().position, arrival);
    }
    gateway.handle_at(&step(114.0, 1.5), 19_000).unwrap();
    gateway.handle_at(&step(120.0, 1.5), 20_000).unwrap();
    assert_eq!(gateway.state().position, [88.0, 0.5, -30.0]);
    assert_eq!(gateway.snapshot().character, world);
}

#[test]
fn one_way_visit_uses_the_live_lot_only_and_drops_a_picked_up_exit() {
    let content = Content::with_catalog(true);
    let mut owner = content.game();
    let (house, list) = decorating_with_list(&mut owner);
    install(&mut owner, &list, 10362, &[(100.0, 0.0), (120.0, 2.0)]);
    let lot = owner.own_house_lot(house).unwrap();
    let mut pads = lot.fixtures.iter().filter(|f| f.fixture_definition_id == 10362);
    let entry = pads.next().unwrap();
    let exit = pads.next().unwrap();
    let mut guest = content.game();
    assert!(guest.admit_foreign_lot(lot.clone(), VISITOR));
    let mut here = CharacterState { zone_id: 25, position: entry.transform.position, ..visitor() };
    guest.handle_in_world(&enter(house), &visitor(), 7_000).unwrap();
    let mut time = 7_000;
    let mut denied = |guest: &mut Gameplay, who: &CharacterState, packet: &[u8]| {
        time += 100;
        assert!(guest.handle_in_world(packet, who, time).unwrap().relocation.is_none());
    };
    denied(&mut guest, &here, &click(entry)); // scene loading
    guest.initialize_world(&here, 7_150).unwrap();
    here.zone_id = 34;
    denied(&mut guest, &here, &click(entry));
    here.zone_id = 25;
    denied(&mut guest, &here, &packets::interact(entry.fixture_guid)); // not its actor
    here.position = exit.transform.position;
    denied(&mut guest, &here, &click(entry)); // distant
    denied(&mut guest, &here, &click(exit)); // one-way
    here.position = entry.transform.position;
    here.position[0] += 4.0; // in interaction reach, outside the automatic trigger
    let out = guest.handle_in_world(&click(entry), &here, 8_000).unwrap();
    let mut expected = exit.transform.position;
    expected[1] += 0.5;
    assert_eq!(out.relocation.unwrap().position, expected);
    assert!(!out.changed && out.house_broadcast.is_none());
    assert_eq!(guest.house_return(), Some(visitor()));
    assert!(guest.state().housing.is_none());
    let removed = owner.handle_in_world(&pickup(exit.fixture_guid), &character(), 9_000).unwrap();
    let update = guest.visit_update(removed.house_broadcast.as_ref().unwrap(), VISITOR);
    assert!(update.contains(&removal(fixture_actor_guid(exit.fixture_guid))));
    let unpaired = guest.handle_in_world(&click(entry), &here, 9_100).unwrap();
    assert!(unpaired.relocation.is_none());
    assert_eq!(guest.abandon_house_for_reconnect(), Some(visitor()));
    assert!(guest.state().housing.is_none());
}

#[test]
fn reload_resolves_only_matching_pads_and_refuses_a_landing_above_the_build_box() {
    let content = Content::with_catalog(true);
    let mut owner = content.game();
    let (house, list) = decorating_with_list(&mut owner);
    install(&mut owner, &list, 10358, &[(96.0, 0.0), (110.0, 60.0)]);
    install(&mut owner, &list, 10363, &[(100.0, 0.0), (120.0, 2.0), (130.0, 3.0)]);
    let saved = serde_json::to_vec(&owner.state()).unwrap();
    let mut loaded = Gameplay::load(&content.0, Some(serde_json::from_slice(&saved).unwrap())).unwrap();
    loaded.handle_in_world(&enter(house), &character(), 7_000).unwrap();
    loaded.initialize_world(&character(), 7_100).unwrap();
    let fixtures = standing(&loaded);
    let at = |x| fixtures.iter().find(|p| p.transform.position[..3] == [x, p.transform.position[1], -30.0]).unwrap();
    let mut here = CharacterState { zone_id: 25, position: at(96.0).transform.position, ..character() };
    let unsafe_exit = loaded.handle_in_world(&click(at(96.0)), &here, 8_000).unwrap();
    assert!(unsafe_exit.relocation.is_none());
    here.position = at(100.0).transform.position;
    let out = loaded.handle_in_world(&click(at(100.0)), &here, 9_000).unwrap();
    let arrival = out.relocation.unwrap().position;
    assert!([[120.0, 2.5, -30.0], [130.0, 3.5, -30.0]].contains(&arrival));
    here.position = arrival;
    let bounce = loaded.handle_in_world(&click(at(arrival[0])), &here, 11_000).unwrap();
    assert!(bounce.relocation.is_none());
    assert_eq!(standing(&loaded), fixtures);
}

#[test]
fn two_condos_in_the_same_scene_cannot_supply_each_others_missing_endpoint() {
    let content = Content::with_catalog(true);
    let mut owner = content.game();
    let (house, list) = decorating_with_list(&mut owner);
    install(&mut owner, &list, 10358, &[(100.0, 0.0)]);
    let foreign = owner.own_house_lot(house).unwrap();
    let mut guest = content.game();
    let grant = guest.handle_in_world(&GRANT, &visitor(), 1_000).unwrap();
    let own = starter_record(&only_list(&grant.replies).records).instance_guid;
    guest.handle_in_world(&enter(own), &visitor(), 2_000).unwrap();
    guest.initialize_world(&visitor(), 3_000).unwrap();
    let selection = selector_of(&list, 10358);
    for packet in [edit(true), ask(selection), pad(selection, 104.0, 0.0)] {
        guest.handle_in_world(&packet, &visitor(), 4_000).unwrap();
    }
    let own_lot = guest.own_house_lot(own).unwrap();
    let pad_click = |lot: &osfr_tools::housing::LotSnapshot| {
        click(lot.fixtures.iter().find(|f| f.fixture_definition_id == 10358).unwrap())
    };
    let targets = [pad_click(&own_lot), pad_click(&foreign)];
    assert!(guest.admit_foreign_lot(foreign, VISITOR));
    let here = CharacterState { zone_id: 25, position: [100.0, 0.0, -30.0], ..visitor() };
    guest.handle_in_world(&enter(house), &here, 5_000).unwrap();
    guest.initialize_world(&here, 6_000).unwrap();
    assert_eq!(guest.visiting_house(), Some(house));
    for target in targets {
        let out = guest.handle_in_world(&target, &here, 7_000).unwrap();
        assert!(out.relocation.is_none());
    }
    assert_eq!(guest.own_house_lots().len(), 2);
    assert_eq!(guest.own_house_lot(own).unwrap(), own_lot);
}
