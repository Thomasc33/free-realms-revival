use super::*;
use osfr_tools::players::PlayerPresentation;
use osfr_tools::social_chat::{ChatChannel, PacketChat};

pub(super) const GUIDS: [u64; 3] = [301, 302, 303];
const NAMES: [&str; 3] = ["P301", "P302", "P303"];

struct Rig {
    sessions: [Session; 3],
    world: SharedWorld,
    scratch: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

fn options(scratch: &Path) -> Options {
    // One canonical test options builder owns the lab paths; this rig only adds the
    // world directory inside its own scratch directory.
    Options {
        world: Some(scratch.join("world")),
        ..super::tests::test_support::options(scratch.join("character.json"))
    }
}

fn sessions(options: &Options) -> [Session; 3] {
    std::array::from_fn(|index| {
        let id = 17 + index as u64;
        let mut session = Session::new(
            SessionId(id),
            "127.0.0.1:12345".parse().unwrap(),
            SessionRequest {
                id: id as u32,
                crc_length: 3,
                buffer_size: 512,
            },
            &options,
            CRC_SEED,
            None,
            None,
        )
        .unwrap();
        session.character_guid = GUIDS[index];
        session.account_guid = GUIDS[index] + 10_000;
        session
    })
}

fn session_key(session: &Session) -> SessionKey {
    SessionKey {
        peer: session.peer,
        connection_id: session.request.id,
    }
}

fn seed_world(world: &mut SharedWorld, sessions: &[Session; 3]) {
    for (index, session) in sessions.iter().enumerate() {
        let guid = GUIDS[index];
        let first = NAMES[index];
        world
            .players
            .join_with_presentation(
                session.id,
                guid + 10_000,
                guid,
                ZoneInstance {
                    zone_id: 1,
                    instance_id: 1,
                },
                [index as f32 * 5.0, 0.0, 0.0],
                0.0,
                PlayerPresentation {
                    character_guid: guid,
                    first_name: first.to_owned(),
                    ..PlayerPresentation::default()
                },
            )
            .unwrap();
        let identity = SocialIdentity {
            account_id: guid + 10_000,
            character_guid: guid,
            name: SocialName::new(first, "").unwrap(),
        };
        world.identities.insert(guid, identity.clone());
        world
            .social
            .register(SocialLists::new(identity).unwrap())
            .unwrap();
        world.social.login(guid).unwrap();
        world.joined.insert(session.id);
        world.active_sessions.insert(guid, session.id);
        world.chat_sessions.insert(
            session.id,
            ChatMember {
                account: session.account_guid,
                name: NameData {
                    fields: [0; 3],
                    first: first.to_owned(),
                    last: String::new(),
                },
                is_member: true,
            },
        );
        world.chat_settings.join(guid, None);
        world.session_keys.insert(session.id, session_key(session));
    }
}

fn rig(name: &str) -> Rig {
    let scratch = std::env::temp_dir().join(format!("osfr-t020-{name}-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let options = options(&scratch);
    let sessions = sessions(&options);
    let mut world = SharedWorld::new();
    seed_world(&mut world, &sessions);
    Rig {
        sessions,
        world,
        scratch,
    }
}

/// The private lab fixture pair `options` points at. A checkout without it (or with a
/// partial copy) skips the session rigs visibly instead of failing `Server::new` in setup.
pub(super) fn fixtures_present() -> bool {
    super::tests::test_support::fixtures_present(&options(&std::env::temp_dir()))
}

/// A partial fixture copy used to reach `Server::new` and panic in setup: the guard must
/// require every lab file the rig opens, not just the first two.
#[test]
fn the_fixture_guard_requires_every_lab_file_server_new_opens() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let scratch = super::tests::test_support::Scratch::new("fixture-guard");
    let reference = scratch.path().join("reference");
    let content = scratch.path().join("content");
    let files = [
        reference.join("manifest.json"),
        content.join("inventory.json"),
        content.join("categories.json"),
        content.join("profiles.json"),
        content.join("opening.json"),
        content.join("opening-abilities.json"),
        content.join("combat.json"),
        content.join("encounters.json"),
        content.join("quests.json"),
    ];
    for file in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"{}").unwrap();
    }
    let mut configured = options(scratch.path());
    configured.reference = reference;
    configured.content = Some(content);
    assert!(
        super::tests::test_support::fixtures_present(&configured),
        "the complete fixture pair is present"
    );
    for file in &files {
        let absent = file.with_extension("absent");
        fs::rename(file, &absent).unwrap();
        assert!(
            !super::tests::test_support::fixtures_present(&configured),
            "{} is required before the rig can load",
            file.display()
        );
        fs::rename(&absent, file).unwrap();
    }
}

pub(super) fn server_rig(name: &str) -> (Server, [SessionKey; 3], PathBuf) {
    let scratch = std::env::temp_dir().join(format!("osfr-t020-{name}-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let mut server = Server::new(options(&scratch)).unwrap();
    let sessions = sessions(&server.options);
    let keys = std::array::from_fn(|index| session_key(&sessions[index]));
    seed_world(&mut server.world, &sessions);
    for (key, session) in keys.into_iter().zip(sessions) {
        server.sessions.insert(key, session);
    }
    (server, keys, scratch)
}

impl Server {
    /// Test probe: the three session-keyed membership views that join/leave must move together.
    /// Used by the socket test, which reaches the real `join_player` through login and transfer.
    pub fn test_membership(&self, guid: u64) -> Option<(bool, bool, bool)> {
        let id = *self.world.active_sessions.get(&guid)?;
        Some((
            self.world.joined.contains(&id),
            self.world.players.contains(id),
            self.world.chat_sessions.contains_key(&id),
        ))
    }
}

fn send(rig: &mut Rig, index: usize, packet: &[u8]) -> Vec<Delivery> {
    send_at(rig, index, packet, 1_000)
}

pub(super) fn route_server(server: &mut Server, key: SessionKey, packet: &[u8]) -> Vec<Delivery> {
    let mut session = server.sessions.remove(&key).unwrap();
    let deliveries = session.route_application(packet, &mut server.world, 1_000);
    server.sessions.insert(key, session);
    deliveries
}

/// The social service is the resolver's own group source, so this assert stays independent of
/// `SharedWorld::chat_session`.
fn chat_group(world: &SharedWorld, session: &Session) -> Option<u64> {
    world.social.group_of(session.character_guid).map(u64::from)
}

pub(super) fn inner(delivery: &Delivery) -> &[u8] {
    assert_eq!(&delivery.bytes[..3], &[5, 0, 1]);
    &delivery.bytes[7..]
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as i32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn put_name(out: &mut Vec<u8>, index: usize) {
    for _ in 0..3 {
        out.extend_from_slice(&0i32.to_le_bytes());
    }
    put_string(out, NAMES[index]);
    put_string(out, "");
}

fn group_header(sub: u16) -> Vec<u8> {
    let mut out = 40u16.to_le_bytes().to_vec();
    out.extend_from_slice(&sub.to_le_bytes());
    out
}

pub(super) fn invite(from: usize, to: usize, group_id: u32) -> Vec<u8> {
    let mut out = group_header(1);
    // Client writer `00c235c0`: the family/sub header is followed by `00a95c50`.
    out.extend_from_slice(&GUIDS[from].to_le_bytes());
    put_name(&mut out, from);
    out.extend_from_slice(&GUIDS[to].to_le_bytes());
    put_name(&mut out, to);
    out.extend_from_slice(&group_id.to_le_bytes());
    out.extend_from_slice(
        &[0u32; 5]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    out
}

pub(super) fn response(from: usize, to: usize, invite_id: u32, accepted: bool) -> Vec<u8> {
    let mut out = group_header(4);
    // Client writer `00a97250`: the family/sub header is followed by `00a95c50`.
    out.extend_from_slice(&GUIDS[from].to_le_bytes());
    put_name(&mut out, from);
    out.extend_from_slice(&GUIDS[to].to_le_bytes());
    put_name(&mut out, to);
    out.extend_from_slice(&invite_id.to_le_bytes());
    out.push(u8::from(accepted));
    out.extend_from_slice(
        &[0u32; 5]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    out
}

/// The client's own leave (`00a7e110`): the constructor leaves the guid unset and the name empty.
fn leave() -> Vec<u8> {
    let mut out = group_header(3);
    out.extend_from_slice(&0xDEAD_BEEF_0BAD_F00D_u64.to_le_bytes());
    out.extend_from_slice(&[0; 5 * 4]);
    out
}

/// The client's own kick (`00a7e2e0`): only the second name and the dword are filled.
fn kick(index: usize) -> Vec<u8> {
    let mut out = group_header(6);
    out.extend_from_slice(&[0; 8 + 5 * 4 + 8]);
    put_name(&mut out, index);
    out.extend_from_slice(&7u32.to_le_bytes());
    out.push(0);
    out
}

/// A, B and C in one party that A leads.
fn party_of_three(rig: &mut Rig) -> u32 {
    for member in [1, 2] {
        let sent = send(rig, 0, &invite(0, member, 0));
        let id = invited_id(&sent, member);
        send(rig, member, &response(0, member, id, true));
    }
    rig.world.social.group_of(GUIDS[0]).unwrap()
}

/// The last 40/8 roster `index` got, as the guids in their order: the client's leader is the first.
fn roster(sent: &[Delivery], index: usize) -> Vec<u64> {
    let delivery = sent.iter().rfind(|delivery| {
        delivery.recipient == SessionId(17 + index as u64) && family_sub(delivery) == (40, 8)
    });
    let bytes = inner(delivery.expect("a 40/8 roster"));
    // One row: guid, three i32, "P30n", "", seven dwords, two flags, one dword.
    let row = 8 + 12 + (4 + 4) + 4 + 28 + 2 + 4;
    assert_eq!(bytes.len(), 8 + row * bytes[4] as usize);
    (bytes[8..].chunks(row)).map(|row| u64::from_le_bytes(row[..8].try_into().unwrap())).collect()
}

#[test]
fn the_clients_own_leave_removes_the_sender_and_the_others_see_it() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("client-leave");
    let group = party_of_three(&mut rig);
    assert!(send(&mut rig, 1, &leave()[..31]).is_empty(), "a short packet changes nothing");
    assert_eq!(rig.world.social.group_members(group), Some(GUIDS.as_slice()));

    // The leader leaves: everyone gets 40/3 with the leaver, and the next in line leads.
    let left = send(&mut rig, 0, &leave());
    for index in 0..3 {
        let notice = left.iter().find(|delivery| {
            delivery.recipient == SessionId(17 + index) && family_sub(delivery) == (40, 3)
        });
        assert_eq!(&inner(notice.unwrap())[4..12], &GUIDS[0].to_le_bytes());
    }
    assert!(!has(&left, 0, 40, 8), "the leaver gets no roster of a party it is not in");
    assert_eq!(roster(&left, 1), [GUIDS[1], GUIDS[2]]);
    assert_eq!(roster(&left, 2), [GUIDS[1], GUIDS[2]]);
    assert_eq!(rig.world.social.group_leader(group), Some(GUIDS[1]));
    assert_eq!(rig.world.social.group_of(GUIDS[0]), None);

    // One member remains: the party ends for both, and a second leave does nothing.
    let left = send(&mut rig, 2, &leave());
    assert!(has(&left, 1, 40, 3) && has(&left, 2, 40, 3));
    assert!(!has(&left, 1, 40, 8));
    assert_eq!(GUIDS.map(|guid| rig.world.social.group_of(guid)), [None; 3]);
    assert!(send(&mut rig, 2, &leave()).is_empty());
}

#[test]
fn the_clients_own_kick_finds_the_member_by_name() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("client-kick");
    assert_eq!(result_for(&send(&mut rig, 0, &kick(1)), 0, 7), Some(1), "no party");
    let group = party_of_three(&mut rig);
    let request = kick(2);
    for end in 0..request.len() {
        assert!(send(&mut rig, 0, &request[..end]).is_empty(), "cut at {end}");
    }
    assert!(send(&mut rig, 0, &[&request[..], &[0]].concat()).is_empty());
    let mut long = request.clone();
    long[52..56].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(send(&mut rig, 0, &long).is_empty(), "a name length beyond the packet");
    assert_eq!(result_for(&send(&mut rig, 1, &request), 1, 7), Some(2), "not the leader");
    assert_eq!(result_for(&send(&mut rig, 0, &kick(0)), 0, 7), Some(3), "not oneself");
    assert_eq!(rig.world.social.group_members(group), Some(GUIDS.as_slice()));

    // Two members with one name: nobody is kicked, neither the right one nor the wrong one.
    let name = |rig: &mut Rig, index: usize, first: &str| {
        let profile = rig.world.social.profile_mut(GUIDS[index]).unwrap();
        profile.name = SocialName::new(first, "").unwrap();
    };
    name(&mut rig, 1, NAMES[2]);
    assert_eq!(result_for(&send(&mut rig, 0, &request), 0, 7), Some(3));
    assert_eq!(rig.world.social.group_members(group), Some(GUIDS.as_slice()));
    name(&mut rig, 1, NAMES[1]);

    let sent = send(&mut rig, 0, &request);
    // Reader `008fb4d0`: kicker, kicked, a dword and a byte, and nothing after them.
    let mut want = group_header(6);
    for index in [0, 2] {
        want.extend_from_slice(&GUIDS[index].to_le_bytes());
        put_name(&mut want, index);
    }
    want.extend_from_slice(&[0; 5]);
    for index in 0..3 {
        let notice = sent.iter().find(|delivery| {
            delivery.recipient == SessionId(17 + index) && family_sub(delivery) == (40, 6)
        });
        assert_eq!(inner(notice.unwrap()), want);
    }
    assert_eq!(roster(&sent, 0), [GUIDS[0], GUIDS[1]]);
    assert_eq!(rig.world.social.group_of(GUIDS[2]), None);
}

fn chat(channel: ChatChannel) -> Vec<u8> {
    social_chat::encode_packet_chat(&PacketChat {
        channel,
        sender_guid: 0,
        target_guid: 0,
        sender_name: NameData::default(),
        target_name: NameData::default(),
        message: "synthetic line".to_owned(),
        position: [0.0; 4],
        guild_guid: 0,
        language: 0,
        area_id: None,
    })
    .unwrap()
}

fn family_sub(delivery: &Delivery) -> (u16, u16) {
    let bytes = inner(delivery);
    (
        u16::from_le_bytes([bytes[0], bytes[1]]),
        u16::from_le_bytes([bytes[2], bytes[3]]),
    )
}

fn has(deliveries: &[Delivery], index: usize, family: u16, sub: u16) -> bool {
    deliveries.iter().any(|delivery| {
        delivery.recipient == SessionId(17 + index as u64) && family_sub(delivery) == (family, sub)
    })
}

fn result_for(deliveries: &[Delivery], index: usize, sub: u16) -> Option<u32> {
    deliveries
        .iter()
        .find(|delivery| {
            delivery.recipient == SessionId(17 + index as u64) && family_sub(delivery) == (40, sub)
        })
        .map(|delivery| u32::from_le_bytes(inner(delivery)[4..8].try_into().unwrap()))
}

fn recipients(deliveries: &[Delivery]) -> Vec<u64> {
    let mut ids: Vec<u64> = deliveries.iter().map(|d| d.recipient.0).collect();
    ids.sort();
    ids
}

fn send_at(rig: &mut Rig, index: usize, packet: &[u8], now_ms: u64) -> Vec<Delivery> {
    rig.sessions[index].route_application(packet, &mut rig.world, now_ms)
}

/// The per-invitation id the client copies from the 40/1 pop-up record and echoes in 40/4.
pub(super) fn invited_id(deliveries: &[Delivery], index: usize) -> u32 {
    let delivery = deliveries
        .iter()
        .find(|delivery| {
            delivery.recipient == SessionId(17 + index as u64) && family_sub(delivery) == (40, 1)
        })
        .expect("target received a 40/1 invite");
    let bytes = inner(delivery);
    let at = bytes.len() - 6 * 4;
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn two_sessions_form_chat_and_leave_a_party_and_refusals_change_nothing() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("party");
    let a = 0;
    let b = 1;
    let c = 2;

    // A singleton cannot invite itself: no solo group and no pending invite may appear.
    let refused = send(&mut rig, c, &invite(c, c, 0));
    assert_eq!(result_for(&refused, c, 2), Some(3));
    assert_eq!(rig.world.social.group_of(GUIDS[c]), None);
    assert_eq!(rig.world.social.group_invitee(GUIDS[c]), None);

    // 40/1 creates the transient leader row (40/8), invites the target, and answers 40/2=0.
    let invited = send(&mut rig, a, &invite(a, b, 0));
    assert!(has(&invited, a, 40, 8));
    assert_eq!(result_for(&invited, a, 2), Some(0));
    assert!(has(&invited, b, 40, 1));
    let b_invite = invited_id(&invited, b);
    let group_id = rig.world.social.group_of(GUIDS[a]).unwrap();
    let pending = rig.world.social.group_invitee(GUIDS[b]);
    assert_eq!(pending, Some((group_id, GUIDS[a])));

    // Repeats and cross-groups refuse against unchanged membership.
    let repeated = send(&mut rig, a, &invite(a, b, group_id));
    assert_eq!(result_for(&repeated, a, 2), Some(6));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending);

    let cross = send(&mut rig, c, &invite(c, b, 0));
    assert_eq!(result_for(&cross, c, 2), Some(4));
    assert_eq!(rig.world.social.group_of(GUIDS[c]), None);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending);

    let self_while_grouped = send(&mut rig, a, &invite(a, a, group_id));
    assert_eq!(result_for(&self_while_grouped, a, 2), Some(3));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending);

    // 40/4 accept fans out the invitation notice, member row and full roster.
    let accepted = send(&mut rig, b, &response(a, b, b_invite, true));
    assert!(has(&accepted, a, 40, 4));
    assert!(has(&accepted, a, 40, 9));
    assert!(has(&accepted, a, 40, 8));
    assert!(has(&accepted, b, 40, 4));
    assert!(has(&accepted, b, 40, 9));
    assert!(has(&accepted, b, 40, 8));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b]].as_slice())
    );

    // B's channel-4 chat reaches A and echoes to B; C is not a member and hears nothing.
    let party_chat = send(&mut rig, b, &chat(ChatChannel::Group));
    assert_eq!(
        recipients(&party_chat),
        vec![rig.sessions[a].id.0, rig.sessions[b].id.0]
    );
    let line = social_chat::decode_packet_chat(inner(
        party_chat
            .iter()
            .find(|delivery| delivery.recipient == rig.sessions[a].id)
            .unwrap(),
    ))
    .unwrap();
    assert_eq!(line.sender_guid, GUIDS[b]);
    assert_eq!(line.sender_name.first, NAMES[b]);
    assert_eq!(line.channel, ChatChannel::Group);
    assert!(send(&mut rig, c, &chat(ChatChannel::Group)).is_empty());

    // Add C, then prove a non-leader cannot kick and the leader can.
    let invited_c = send(&mut rig, a, &invite(a, c, group_id));
    let c_invite = invited_id(&invited_c, c);
    let accepted_c = send(&mut rig, c, &response(a, c, c_invite, true));
    assert!(has(&accepted_c, a, 40, 8));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b], GUIDS[c]].as_slice())
    );

    let refused_kick = send(&mut rig, b, &kick(a));
    assert_eq!(result_for(&refused_kick, b, 7), Some(2));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b], GUIDS[c]].as_slice())
    );

    let kicked = send(&mut rig, a, &kick(c));
    assert!(has(&kicked, a, 40, 6));
    assert!(has(&kicked, b, 40, 6));
    assert!(has(&kicked, c, 40, 6));
    assert!(has(&kicked, a, 40, 8));
    assert_eq!(rig.world.social.group_of(GUIDS[c]), None);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b]].as_slice())
    );
    assert_eq!(chat_group(&rig.world, &rig.sessions[c]), None);
    rig.sessions[c].spam_gate = SpamGate::default();
    assert!(send(&mut rig, c, &chat(ChatChannel::Group)).is_empty());

    // 40/3 leaves; with one member left the volatile party dissolves for both players.
    let left = send(&mut rig, b, &leave());
    assert!(has(&left, a, 40, 3));
    assert!(has(&left, b, 40, 3));
    assert_eq!(rig.world.social.group_of(GUIDS[a]), None);
    assert_eq!(rig.world.social.group_of(GUIDS[b]), None);
    assert!(send(&mut rig, a, &chat(ChatChannel::Group)).is_empty());
}

#[test]
fn interleaved_invites_cannot_overlap_membership_or_group_chat() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("interleaved");
    let (a, b, c) = (0, 1, 2);

    // A invited B, but B created a different party and C joined it first.
    let invited_b = send(&mut rig, a, &invite(a, b, 0));
    let a_invite = invited_id(&invited_b, b);
    let a_group = rig.world.social.group_of(GUIDS[a]).unwrap();
    let invited_c = send(&mut rig, b, &invite(b, c, 0));
    let b_invite = invited_id(&invited_c, c);
    let b_group = rig.world.social.group_of(GUIDS[b]).unwrap();
    assert_ne!(a_group, b_group);
    send(&mut rig, c, &response(b, c, b_invite, true));

    // B's stale acceptance of A's invite must leave both parties untouched.
    let refused = send(&mut rig, b, &response(a, b, a_invite, true));
    assert_eq!(result_for(&refused, b, 5), Some(1));
    assert_eq!(rig.world.social.group_of(GUIDS[a]), Some(a_group));
    assert_eq!(rig.world.social.group_of(GUIDS[b]), Some(b_group));
    assert_eq!(rig.world.social.group_of(GUIDS[c]), Some(b_group));
    assert_eq!(
        rig.world.social.group_members(a_group),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(
        rig.world.social.group_members(b_group),
        Some([GUIDS[b], GUIDS[c]].as_slice())
    );
    assert_eq!(
        rig.world.social.group_invitee(GUIDS[b]),
        Some((a_group, GUIDS[a]))
    );

    // Chat follows the same canonical mappings as both rosters.
    let b_chat = send(&mut rig, b, &chat(ChatChannel::Group));
    assert_eq!(
        recipients(&b_chat),
        vec![rig.sessions[b].id.0, rig.sessions[c].id.0]
    );
    let a_chat = send(&mut rig, a, &chat(ChatChannel::Group));
    assert_eq!(recipients(&a_chat), vec![rig.sessions[a].id.0]);

    // C leaving dissolves B's two-member party, not A's unrelated party.
    send(&mut rig, c, &leave());
    assert_eq!(rig.world.social.group_of(GUIDS[a]), Some(a_group));
    assert_eq!(rig.world.social.group_of(GUIDS[b]), None);
    assert_eq!(rig.world.social.group_of(GUIDS[c]), None);
    assert_eq!(
        rig.world.social.group_members(a_group),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(
        rig.world.social.group_invitee(GUIDS[b]),
        Some((a_group, GUIDS[a]))
    );
    assert_eq!(
        chat_group(&rig.world, &rig.sessions[a]),
        Some(u64::from(a_group))
    );
    assert_eq!(chat_group(&rig.world, &rig.sessions[b]), None);
    assert_eq!(chat_group(&rig.world, &rig.sessions[c]), None);
    rig.sessions[b].spam_gate = SpamGate::default();
    assert!(send(&mut rig, b, &chat(ChatChannel::Group)).is_empty());
}

#[test]
fn late_accept_is_refused_by_the_request_without_a_cleanup_tick() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("late-accept");
    let member = 0;
    let target = 1;
    let invited = send_at(&mut rig, member, &invite(member, target, 0), 1_000);
    let invite_id = invited_id(&invited, target);
    let group_id = rig.world.social.group_of(GUIDS[member]).unwrap();
    let members_before = rig.world.social.group_members(group_id).unwrap().to_vec();
    let groups_before = GUIDS.map(|guid| rig.world.social.group_of(guid));
    let profiles_before = GUIDS.map(|guid| rig.world.social.profile(guid).cloned());

    // A forged generation is refused while the invite is still fresh and consumes nothing.
    let pending = rig.world.social.group_invitee(GUIDS[target]);
    let forged = send_at(
        &mut rig,
        target,
        &response(member, target, invite_id.wrapping_add(1), true),
        2_000,
    );
    assert_eq!(result_for(&forged, target, 5), Some(3));
    assert!(!has(&forged, member, 40, 4));
    assert_eq!(rig.world.social.group_invitee(GUIDS[target]), pending);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some(members_before.as_slice())
    );

    let refused = send_at(
        &mut rig,
        target,
        &response(member, target, invite_id, true),
        61_000,
    );

    assert_eq!(result_for(&refused, target, 5), Some(3));
    assert!(!has(&refused, member, 40, 4));
    assert!(!has(&refused, target, 40, 4));
    assert_eq!(rig.world.social.group_invitee(GUIDS[target]), None);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some(members_before.as_slice())
    );
    assert_eq!(
        GUIDS.map(|guid| rig.world.social.group_of(guid)),
        groups_before
    );
    assert_eq!(
        GUIDS.map(|guid| rig.world.social.profile(guid).cloned()),
        profiles_before
    );
}

#[test]
fn replacement_invite_expires_the_previous_row_before_capacity_check() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("replacement");
    let (a, b, c) = (0, 1, 2);
    let first = send_at(&mut rig, a, &invite(a, b, 0), 1_000);
    let old_invite = invited_id(&first, b);
    let old_group = rig.world.social.group_of(GUIDS[a]).unwrap();

    let replacement = send_at(&mut rig, c, &invite(c, b, 0), 61_000);
    assert_eq!(result_for(&replacement, c, 2), Some(0));
    let new_invite = invited_id(&replacement, b);
    assert_ne!(old_invite, new_invite);
    let replacement_group = rig.world.social.group_of(GUIDS[c]).unwrap();
    assert_eq!(
        rig.world.social.group_invitee(GUIDS[b]),
        Some((replacement_group, GUIDS[c]))
    );

    let stale = send_at(&mut rig, b, &response(a, b, old_invite, true), 61_001);
    assert_eq!(result_for(&stale, b, 5), Some(3));
    assert_eq!(
        rig.world.social.group_invitee(GUIDS[b]),
        Some((replacement_group, GUIDS[c]))
    );
    assert_eq!(
        rig.world.social.group_members(old_group),
        Some([GUIDS[a]].as_slice())
    );
    assert_eq!(
        rig.world.social.group_members(replacement_group),
        Some([GUIDS[c]].as_slice())
    );

    let stale_decline = send_at(&mut rig, b, &response(a, b, old_invite, false), 61_002);
    assert_eq!(result_for(&stale_decline, b, 5), Some(3));
    assert!(!has(&stale_decline, a, 40, 4));
    assert!(!has(&stale_decline, b, 40, 4));
    assert_eq!(
        rig.world.social.group_invitee(GUIDS[b]),
        Some((replacement_group, GUIDS[c]))
    );

    let accepted = send_at(&mut rig, b, &response(c, b, new_invite, true), 61_003);
    assert!(has(&accepted, c, 40, 4));
    assert_eq!(
        rig.world.social.group_members(replacement_group),
        Some([GUIDS[c], GUIDS[b]].as_slice())
    );
}

#[test]
fn same_group_reinvitation_binds_responses_to_the_new_generation() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("reinvite-generation");
    let (a, b) = (0, 1);
    let first = send_at(&mut rig, a, &invite(a, b, 0), 1_000);
    let stale_id = invited_id(&first, b);
    let group_id = rig.world.social.group_of(GUIDS[a]).unwrap();

    // The invite-side sweep drops the expired row; the same leader then invites the
    // same target into the same live group, so the group id is unchanged.
    let replacement = send_at(&mut rig, a, &invite(a, b, group_id), 61_000);
    assert_eq!(result_for(&replacement, a, 2), Some(0));
    let fresh_id = invited_id(&replacement, b);
    assert_ne!(stale_id, fresh_id);
    // The echoed generation is not the live group id, so a group-id guard (the F134 bug)
    // cannot accept the fresh pop-up either.
    assert_ne!(fresh_id, group_id);
    let pending = rig.world.social.group_invitee(GUIDS[b]);
    assert_eq!(pending, Some((group_id, GUIDS[a])));
    let members = rig.world.social.group_members(group_id).unwrap().to_vec();
    let groups = GUIDS.map(|guid| rig.world.social.group_of(guid));
    let profiles = GUIDS.map(|guid| rig.world.social.profile(guid).cloned());

    // Both answers to the expired pop-up are refused without consuming the replacement.
    for (accepted, now_ms) in [(false, 62_000), (true, 62_001)] {
        let stale = send_at(&mut rig, b, &response(a, b, stale_id, accepted), now_ms);
        assert_eq!(result_for(&stale, b, 5), Some(3));
        assert!(!has(&stale, a, 40, 4));
        assert!(!has(&stale, b, 40, 4));
        assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending);
        assert_eq!(
            rig.world.social.group_members(group_id),
            Some(members.as_slice())
        );
        assert_eq!(GUIDS.map(|guid| rig.world.social.group_of(guid)), groups);
        assert_eq!(
            GUIDS.map(|guid| rig.world.social.profile(guid).cloned()),
            profiles
        );
    }

    // The new pop-up's generation succeeds and joins the existing group.
    let accepted = send_at(&mut rig, b, &response(a, b, fresh_id, true), 62_002);
    assert!(has(&accepted, a, 40, 4));
    assert!(has(&accepted, b, 40, 4));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b]].as_slice())
    );
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), None);
}

#[test]
fn native_group_packets_carry_no_padding_after_the_header() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("native-wire");
    let (a, b) = (0, 1);

    // Client writer `00c235c0` -> `0090ae60` (u16 family, u16 subtype) + `00a95c50`
    // (two guid/NameData records and the +0x120 dword) + five dwords. The fixture is
    // byte-checked against reader `00912090` before it drives the router.
    let request = invite(a, b, 0);
    assert_eq!(&request[..4], &[40, 0, 1, 0]);
    assert_eq!(&request[4..12], &GUIDS[a].to_le_bytes());
    assert_eq!(&request[12..24], &[0; 12]);
    assert_eq!(i32::from_le_bytes(request[24..28].try_into().unwrap()), 4);
    assert_eq!(&request[28..32], NAMES[a].as_bytes());
    assert_eq!(i32::from_le_bytes(request[32..36].try_into().unwrap()), 0);
    assert_eq!(&request[36..44], &GUIDS[b].to_le_bytes());
    assert_eq!(&request[56..60], &4i32.to_le_bytes());
    assert_eq!(&request[60..64], NAMES[b].as_bytes());
    assert_eq!(i32::from_le_bytes(request[64..68].try_into().unwrap()), 0);
    assert_eq!(&request[68..72], &[0; 4]);
    assert_eq!(&request[72..92], &[0; 20]);
    assert_eq!(request.len(), 92, "header + records + dword + five dwords");

    let invited = send(&mut rig, a, &request);
    assert!(has(&invited, b, 40, 1));
    let delivery = invited
        .iter()
        .find(|delivery| {
            delivery.recipient == rig.sessions[b].id && family_sub(delivery) == (40, 1)
        })
        .unwrap();
    let bytes = inner(delivery);
    assert_eq!(&bytes[..4], &[40, 0, 1, 0]);
    assert_eq!(
        &bytes[4..12],
        &GUIDS[a].to_le_bytes(),
        "inviter guid follows the header"
    );
    assert_eq!(&bytes[36..44], &GUIDS[b].to_le_bytes());
    let invite_id = u32::from_le_bytes(bytes[68..72].try_into().unwrap());
    assert_ne!(invite_id, 0);
    assert_eq!(&bytes[72..92], &[0; 20]);
    assert_eq!(bytes.len(), 92);

    let group_id = rig.world.social.group_of(GUIDS[a]).unwrap();
    let pending = rig.world.social.group_invitee(GUIDS[b]);
    let members = rig.world.social.group_members(group_id).unwrap().to_vec();
    let groups = GUIDS.map(|guid| rig.world.social.group_of(guid));

    // The old four-byte padding (the bug) is refused by the exact-length reader and
    // changes nothing. Client writer `00a97250` order is header, record, byte, five dwords.
    let response = response(a, b, invite_id, true);
    assert_eq!(&response[..4], &[40, 0, 4, 0]);
    assert_eq!(
        u32::from_le_bytes(response[68..72].try_into().unwrap()),
        invite_id
    );
    assert_eq!(response[72], 1);
    assert_eq!(&response[73..93], &[0; 20]);
    assert_eq!(response.len(), 93);
    let mut padded = group_header(4);
    padded.extend_from_slice(&[0; 4]);
    padded.extend_from_slice(&response[4..]);
    let refused = send(&mut rig, b, &padded);
    assert!(refused.is_empty(), "a padded 40/4 is dropped by the parser");
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some(members.as_slice())
    );
    assert_eq!(GUIDS.map(|guid| rig.world.social.group_of(guid)), groups);

    // The native response is accepted and the server's 40/4 notice keeps the same order.
    let accepted = send(&mut rig, b, &response);
    assert!(has(&accepted, a, 40, 4));
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b]].as_slice())
    );
    let notice = accepted
        .iter()
        .find(|delivery| {
            delivery.recipient == rig.sessions[a].id && family_sub(delivery) == (40, 4)
        })
        .unwrap();
    let notice = inner(notice);
    assert_eq!(&notice[..4], &[40, 0, 4, 0]);
    assert_eq!(&notice[4..12], &GUIDS[a].to_le_bytes());
    assert_eq!(&notice[36..44], &GUIDS[b].to_le_bytes());
    assert_eq!(
        u32::from_le_bytes(notice[68..72].try_into().unwrap()),
        group_id
    );
    assert_eq!(notice[72], 1);
    assert_eq!(&notice[73..93], &[0; 20]);
    assert_eq!(notice.len(), 93);
}

#[test]
fn server_configuration_applies_bounded_group_invite_lifetime() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("osfr-t020-config-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let mut configured = options(&scratch);
    configured.group_invite_ttl_ms = 1_000;
    let server = Server::new(configured).unwrap();
    assert_eq!(server.world.social.group_invite_ttl_ms(), 1_000);
    drop(server);

    let mut invalid = options(&scratch);
    invalid.group_invite_ttl_ms = 999;
    assert!(Server::new(invalid).is_err());
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn disconnect_dissolves_the_party_and_clears_party_chat_for_the_survivor() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("disconnect");
    let (a, b) = (0, 1);
    let invited = send(&mut rig, a, &invite(a, b, 0));
    let invite_id = invited_id(&invited, b);
    let group_id = rig.world.social.group_of(GUIDS[a]).unwrap();
    send(&mut rig, b, &response(a, b, invite_id, true));
    assert_eq!(
        chat_group(&rig.world, &rig.sessions[a]),
        Some(u64::from(group_id))
    );
    assert_eq!(
        chat_group(&rig.world, &rig.sessions[b]),
        Some(u64::from(group_id))
    );

    // This is the same order as `Server::end_session`: remove the player/chat row, then
    // disconnect the social state. The survivor must lose the dissolved channel too.
    rig.world.leave_player(rig.sessions[b].id);
    assert!(!rig.world.players.contains(rig.sessions[b].id));
    assert!(rig.world.chat_session(rig.sessions[b].id).is_none());
    let delivered = rig.world.social_disconnect(GUIDS[b]).unwrap();
    assert!(delivered.iter().any(
        |delivery| delivery.recipient == rig.sessions[a].id && family_sub(delivery) == (40, 3)
    ));
    assert_eq!(rig.world.social.group_of(GUIDS[a]), None);
    assert_eq!(chat_group(&rig.world, &rig.sessions[a]), None);
    assert!(send(&mut rig, a, &chat(ChatChannel::Group)).is_empty());
}

#[test]
fn chat_identity_is_the_live_registry_row_through_join_leave_and_end_session() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    // The production join is covered through the real socket by
    // `two_bot_socket_membership_and_transfer`; this test drives the leave and end-session
    // halves of the same three-way invariant.
    let mut rig = rig("chat-identity");
    assert!(rig.world.joined.contains(&rig.sessions[1].id));
    assert!(rig.world.players.contains(rig.sessions[1].id));
    assert!(rig.world.chat_session(rig.sessions[1].id).is_some());
    rig.world.leave_player(rig.sessions[1].id);
    assert!(!rig.world.joined.contains(&rig.sessions[1].id));
    assert!(!rig.world.players.contains(rig.sessions[1].id));
    assert!(rig.world.chat_session(rig.sessions[1].id).is_none());
    assert!(rig.world.chat_session(rig.sessions[0].id).is_some());
    drop(rig);

    // Full teardown through `Server::end_session`: the ended session leaves all three sets
    // and the survivor keeps the derived chat identity.
    let (mut server, keys, scratch) = server_rig("chat-identity-end");
    let ended = server.sessions[&keys[1]].id;
    let survivor = server.sessions[&keys[0]].id;
    assert_eq!(
        server.world.chat_session(survivor).unwrap().name.first,
        NAMES[0]
    );
    assert_eq!(server.test_membership(GUIDS[1]), Some((true, true, true)));
    let session = server.sessions.remove(&keys[1]).unwrap();
    server.end_session(keys[1], session, "test_identity");
    assert!(!server.world.joined.contains(&ended));
    assert!(!server.world.players.contains(ended));
    assert!(server.world.chat_session(ended).is_none());
    assert_eq!(server.test_membership(GUIDS[0]), Some((true, true, true)));
    assert_eq!(
        server.world.chat_session(survivor).unwrap().name.first,
        NAMES[0]
    );
    drop(server);
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn end_session_of_the_owner_dissolves_the_party_and_clears_survivor_chat() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let (mut server, keys, scratch) = server_rig("end-session-owner");
    let (a, b) = (0, 1);
    let invited = route_server(&mut server, keys[a], &invite(a, b, 0));
    let invite_id = invited_id(&invited, b);
    let group_id = server.world.social.group_of(GUIDS[a]).unwrap();
    route_server(&mut server, keys[b], &response(a, b, invite_id, true));
    assert_eq!(
        chat_group(&server.world, &server.sessions[&keys[a]]),
        Some(u64::from(group_id))
    );

    let session_b = server.sessions.remove(&keys[b]).unwrap();
    server.end_session(keys[b], session_b, "test_owner");

    assert_eq!(server.world.social.group_of(GUIDS[a]), None);
    assert_eq!(server.world.social.group_of(GUIDS[b]), None);
    assert_eq!(server.world.social.group_members(group_id), None);
    assert_eq!(chat_group(&server.world, &server.sessions[&keys[a]]), None);
    assert!(!server.world.active_sessions.contains_key(&GUIDS[b]));
    assert!(route_server(&mut server, keys[a], &chat(ChatChannel::Group)).is_empty());

    drop(server);
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn stale_non_owning_end_session_preserves_the_live_party_and_chat() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let (mut server, keys, scratch) = server_rig("end-session-stale");
    let (a, b) = (0, 1);
    let invited = route_server(&mut server, keys[a], &invite(a, b, 0));
    let invite_id = invited_id(&invited, b);
    let group_id = server.world.social.group_of(GUIDS[a]).unwrap();
    route_server(&mut server, keys[b], &response(a, b, invite_id, true));

    let live_b_id = server.sessions[&keys[b]].id;
    let mut stale = Session::new(
        SessionId(40),
        "127.0.0.1:12348".parse().unwrap(),
        SessionRequest {
            id: 40,
            crc_length: 3,
            buffer_size: 512,
        },
        &server.options,
        CRC_SEED,
        None,
        None,
    )
    .unwrap();
    stale.character_guid = GUIDS[b];
    stale.account_guid = GUIDS[b] + 10_000;
    let stale_key = session_key(&stale);
    server.world.session_keys.insert(stale.id, stale_key);
    server.sessions.insert(stale_key, stale);

    let memberships = GUIDS.map(|guid| server.world.social.group_of(guid));
    let roster = server
        .world
        .social
        .group_members(group_id)
        .unwrap()
        .to_vec();
    let chat_groups = [a, b].map(|index| chat_group(&server.world, &server.sessions[&keys[index]]));

    let stale = server.sessions.remove(&stale_key).unwrap();
    server.end_session(stale_key, stale, "duplicate_session");

    assert!(server.sessions.contains_key(&keys[b]));
    assert_eq!(server.world.active_sessions[&GUIDS[b]], live_b_id);
    assert_eq!(
        GUIDS.map(|guid| server.world.social.group_of(guid)),
        memberships
    );
    assert_eq!(
        server.world.social.group_members(group_id),
        Some(roster.as_slice())
    );
    assert_eq!(
        [a, b].map(|index| chat_group(&server.world, &server.sessions[&keys[index]])),
        chat_groups
    );
    let party_chat = route_server(&mut server, keys[a], &chat(ChatChannel::Group));
    assert_eq!(
        recipients(&party_chat),
        vec![server.sessions[&keys[a]].id.0, live_b_id.0]
    );

    drop(server);
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn forged_body_identities_do_not_select_another_character_or_invite() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let mut rig = rig("forged-body");
    let (a, b, c) = (0, 1, 2);
    let invited_b = send(&mut rig, a, &invite(a, b, 0));
    let group_id = rig.world.social.group_of(GUIDS[a]).unwrap();
    let invited_c = send(&mut rig, a, &invite(a, c, 0));
    let invite_b = invited_id(&invited_b, b);
    let invite_c = invited_id(&invited_c, c);
    assert_ne!(invite_b, invite_c);
    let pending_b = rig.world.social.group_invitee(GUIDS[b]);
    let pending_c = rig.world.social.group_invitee(GUIDS[c]);
    assert_eq!(pending_b, Some((group_id, GUIDS[a])));
    assert_eq!(pending_c, Some((group_id, GUIDS[a])));

    // A 40/4 body can name another character and quote that character's
    // invitation token. The parser consumes the identity fields for the fixed
    // shape; only the authenticated session GUID and its own token select the
    // pending invite.
    let refused = send(&mut rig, b, &response(a, c, invite_c, true));
    assert_eq!(result_for(&refused, b, 5), Some(3));
    assert!(!has(&refused, a, 40, 4));
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), pending_b);
    assert_eq!(rig.world.social.group_invitee(GUIDS[c]), pending_c);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a]].as_slice())
    );

    // The same forged body with B's own token still acts on B, the
    // authenticated session, not on the C named inside the body.
    let accepted = send(&mut rig, b, &response(a, c, invite_b, true));
    assert!(has(&accepted, a, 40, 4));
    assert!(has(&accepted, b, 40, 4));
    assert!(!has(&accepted, c, 40, 4));
    assert_eq!(rig.world.social.group_invitee(GUIDS[b]), None);
    assert_eq!(rig.world.social.group_invitee(GUIDS[c]), pending_c);
    assert_eq!(rig.world.social.group_of(GUIDS[b]), Some(group_id));
    assert_eq!(rig.world.social.group_of(GUIDS[c]), None);
    assert_eq!(
        rig.world.social.group_members(group_id),
        Some([GUIDS[a], GUIDS[b]].as_slice())
    );
}

/// F182: the big-heart claim is keyed by the picker's committed instance, so
/// the same authored kill id in another instance is a new kill, and a picker
/// with no committed place claims nothing. Drives the real `SharedWorld::heal_group`.
#[test]
fn f182_a_big_heart_group_heal_claims_the_pickers_instance() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let (mut server, keys, scratch) = server_rig("f182-heal");
    // One group: A picks up the heart, B is the hurt member.
    let invited = route_server(&mut server, keys[0], &invite(0, 1, 0));
    let invite_id = invited_id(&invited, 1);
    route_server(&mut server, keys[1], &response(0, 1, invite_id, true));
    enter_member(&mut server.membership, GUIDS[0], None);
    enter_member(&mut server.membership, GUIDS[1], None);
    let hurt = damaged_gateway(&server, keys[1], 100);
    hurt_member(&mut server, keys[1], &hurt);

    group_heal(&mut server, keys[0], (7, 9));
    let after_first = member_health(&server, keys[1]);
    assert!(
        after_first > 100,
        "a big heart heals the hurt group member: {after_first}"
    );
    group_heal(&mut server, keys[0], (7, 9));
    assert_eq!(
        member_health(&server, keys[1]),
        after_first,
        "one group heal per kill"
    );

    // The same authored kill id in another instance is a new kill.
    let child = server
        .membership
        .create_child_instance(
            0,
            0,
            osfr_tools::world::InstanceKind::Encounter { encounter_id: 0 },
            0,
        )
        .unwrap();
    enter_member(&mut server.membership, GUIDS[0], Some(child));
    enter_member(&mut server.membership, GUIDS[1], Some(child));
    hurt_member(&mut server, keys[1], &hurt);
    group_heal(&mut server, keys[0], (7, 9));
    assert!(
        member_health(&server, keys[1]) > 100,
        "the same kill id in another instance is a separate kill"
    );

    // A picker with no committed place refuses without consuming the kill.
    server.membership.leave(GUIDS[0], 0);
    hurt_member(&mut server, keys[1], &hurt);
    group_heal(&mut server, keys[0], (8, 10));
    assert_eq!(member_health(&server, keys[1]), 100);
    enter_member(&mut server.membership, GUIDS[0], Some(child));
    group_heal(&mut server, keys[0], (8, 10));
    assert!(
        member_health(&server, keys[1]) > 100,
        "a refused claim consumed nothing"
    );

    drop(server);
    fs::remove_dir_all(scratch).unwrap();
}

/// F234: the heal filter is (zone, instance), not just zone. A group member in
/// a child instance of the picker's zone must not be healed or saved; once the
/// member moves into the picker's instance a fresh kill heals once.
#[test]
fn f234_a_cross_instance_group_member_is_not_healed_or_saved() {
    if !super::tests::test_support::bin_test_target("t020") {
        return;
    }
    let (mut server, keys, scratch) = server_rig("f234-heal");
    let invited = route_server(&mut server, keys[0], &invite(0, 1, 0));
    let invite_id = invited_id(&invited, 1);
    let group = server.world.social.group_of(GUIDS[0]).unwrap();
    route_server(&mut server, keys[1], &response(0, 1, invite_id, true));
    // The 40/2 token is per invitation, not the group id: assert the party
    // exists, so the cross-instance refusal below is not a solo no-op.
    assert_eq!(
        server.world.social.group_of(GUIDS[1]),
        Some(group),
        "the hurt member is in the picker's party"
    );
    // A is in zone 0's public instance; B is in a child of the same zone.
    enter_member(&mut server.membership, GUIDS[0], None);
    let child = server
        .membership
        .create_child_instance(
            0,
            0,
            osfr_tools::world::InstanceKind::Encounter { encounter_id: 0 },
            0,
        )
        .unwrap();
    enter_member(&mut server.membership, GUIDS[1], Some(child));
    let hurt = damaged_gateway(&server, keys[1], 100);
    hurt_member(&mut server, keys[1], &hurt);
    let save_path = server.sessions[&keys[1]].state_path.clone();
    let saved_before = fs::read(&save_path).ok();

    group_heal(&mut server, keys[0], (7, 9));
    assert_eq!(
        member_health(&server, keys[1]),
        100,
        "a member in another instance of the same zone is not healed"
    );
    assert_eq!(
        fs::read(&save_path).ok(),
        saved_before,
        "the refused cross-instance heal writes no save"
    );

    // B joins A's instance: a fresh kill heals once per kill.
    enter_member(&mut server.membership, GUIDS[1], None);
    group_heal(&mut server, keys[0], (7, 10));
    let healed = member_health(&server, keys[1]);
    assert!(healed > 100, "the same-instance member is healed");
    assert_ne!(
        fs::read(&save_path).ok(),
        saved_before,
        "the accepted same-instance heal saves the member"
    );
    group_heal(&mut server, keys[0], (7, 10));
    assert_eq!(
        member_health(&server, keys[1]),
        healed,
        "one group heal per kill"
    );

    drop(server);
    fs::remove_dir_all(scratch).unwrap();
}

pub(super) fn enter_member(membership: &mut World, guid: u64, target: Option<i32>) {
    let change = membership
        .prepare_membership(guid, 0, target, WorldPose::ORIGIN, true, 0)
        .unwrap();
    membership.commit_membership(change);
}

/// One opening-campaign gateway for `key` at `health` (parsed once per test).
fn damaged_gateway(server: &Server, key: SessionKey, health: u32) -> Gateway {
    let content = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../lab/references/rust-opening-cooking-original-assets");
    let character = server.sessions[&key].gateway.state().clone();
    let mut state = Gameplay::load(&content, None).unwrap().state();
    state.encounter.as_mut().unwrap().player_health = health;
    Gateway::load_gameplay(&server.options.reference, character, &content, Some(state)).unwrap()
}

fn hurt_member(server: &mut Server, key: SessionKey, gateway: &Gateway) {
    server.sessions.get_mut(&key).unwrap().gateway = Box::new(gateway.clone());
}

fn member_health(server: &Server, key: SessionKey) -> u32 {
    server
        .sessions
        .get(&key)
        .unwrap()
        .gateway
        .snapshot()
        .gameplay
        .unwrap()
        .encounter
        .unwrap()
        .player_health
}

fn group_heal(server: &mut Server, picker: SessionKey, kill: (u64, u64)) {
    let session = &server.sessions[&picker];
    server.world
        .heal_group(
            session.character_guid,
            session.gateway.state().zone_id,
            osfr_tools::encounter::GroupHeal::percent(50, kill),
            &mut server.membership,
            &mut server.sessions,
        );
}

/// Family 101 through the session: one player opens a game from the list, another takes the
/// other seat, the host starts it, and a player who leaves the world gives the seat up.
#[test]
fn a_lobby_game_seats_two_and_frees_a_seat_when_a_player_leaves() {
    const CHESS: u32 = 4;
    let mut rig = rig("lobby");
    let [host, guest, _] = &mut rig.sessions;
    let world = &mut rig.world;
    room_routing::open(host, world, CHESS);
    room_routing::open(guest, world, CHESS);
    assert_eq!(world.rooms.watching(GUIDS[0]), Some(CHESS));

    // A real 101/5's start: two words, the lobby type, then one setting.
    let mut create = vec![101, 0, 5];
    for word in [1u32, 0, CHESS, 1, 11, 1] {
        create.extend(word.to_le_bytes());
    }
    let created = room_routing::application(host, &create, world, 0).unwrap();
    let to = |deliveries: &[Delivery], session: &Session| {
        deliveries.iter().filter(|d| d.recipient == session.id).count()
    };
    assert!(to(&created, host) >= 2, "the host's seat and the list's row");
    assert_eq!(to(&created, guest), 1, "the list's row");
    let id = world.rooms.room_of(GUIDS[0]).unwrap().id;
    let row = world.rooms.room(id).unwrap().row();
    assert_eq!((row.options, row.players), (vec![(11, 1)], 1), "the list hides a row without them");

    let mut join = vec![101, 0, 1];
    join.extend(id.to_le_bytes());
    join.extend(CHESS.to_le_bytes());
    assert!(!room_routing::application(guest, &join, world, 0).unwrap().is_empty());
    assert_eq!(world.rooms.room_of(GUIDS[1]).unwrap().id, id);

    let mut start = vec![101, 0, 3];
    start.extend(id.to_le_bytes());
    start.extend(CHESS.to_le_bytes());
    let started = room_routing::application(host, &start, world, 1_000).unwrap();
    assert_eq!((to(&started, host), to(&started, guest)), (1, 1));

    // Past START a seat goes by quitting the game or leaving the world, not by 101/2.
    let mut leave = vec![101, 0, 2];
    leave.extend(id.to_le_bytes());
    leave.extend(CHESS.to_le_bytes());
    assert!(room_routing::application(guest, &leave, world, 1_000).unwrap().is_empty());
    assert_eq!(world.rooms.room_of(GUIDS[1]).unwrap().id, id);

    world.leave_rooms(GUIDS[1]);
    assert!(world.rooms.room_of(GUIDS[1]).is_none());
    assert_eq!(world.rooms.watching(GUIDS[1]), None);

    // Malformed or foreign packets do nothing.
    assert_eq!(room_routing::application(host, &[101, 0, 1, 9], world, 0).unwrap().len(), 0);
    assert!(room_routing::application(host, &[26, 0, 10, 0], world, 0).is_none());
}
