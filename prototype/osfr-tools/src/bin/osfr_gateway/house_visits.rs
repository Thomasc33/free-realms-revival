//! T872 house visits: another player's lot, served to a visitor and kept live.
//!
//! Before a session's message is handled, each 127/19 (enter) or 127/14 (list houses) in it that
//! names a lot the visitor may enter gets a read-only copy from the selected owner session
//! or, when offline, its validated current save. The ordinary housing service answers it.
//! After the message, `settle` drops every copy except the lot the visitor is inside, so a listing
//! or a refused enter keeps nothing. After an owner's edit commits, each visitor inside that lot
//! gets its copy replaced and the edit's packets.
//!
//! A refused visit gets the same missing-lot response whether the owner is online or not.
//! A listing, an earlier entry or a publication record is not a pass for a later request.
use super::*;
use osfr_tools::housing::{LotSnapshot, PERMISSION_CAN_VISIT};
use osfr_tools::housing_service::{HouseBroadcast, Request, decode_request};
use std::cell::LazyCell;

/// None means neither visits nor publication may disclose this owner's lots. A profile
/// already in the social service is authoritative; a cold lookup must not register it or
/// arrange for the guest's transaction to save it.
pub(super) fn relationship(
    world: &SharedWorld,
    state: &Path,
    owner: u64,
    owner_account: u64,
    visitor: u64,
) -> Option<bool> {
    let guest = world.social.profile(visitor)?;
    if owner == visitor || world.social.ignores_either(owner, visitor) {
        return None;
    }
    if let Some(profile) = world.social.profile(owner) {
        return (profile.account_id == owner_account)
            .then(|| world.social.house_friends(owner, visitor));
    }
    let path = social_path(&character_state_path(state, owner));
    match SocialLists::load(&path, owner_account, owner) {
        Ok(profile) if !profile.ignored.contains_key(&visitor) => {
            Some(guest.friends.contains_key(&owner) && profile.friends.contains_key(&visitor))
        }
        // A character with no social changes need not have a list yet.
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(false),
        _ => None,
    }
}

/// Only the canonical gameplay envelope, never a stale backup or a legacy side payload.
/// The caller resolves the owner's account and checks for a selected session first.
pub(super) fn offline_lots(
    gameplay: &Gameplay,
    state: &Path,
    owner: u64,
    house: Option<u64>,
) -> Option<Vec<LotSnapshot>> {
    let catalog = gameplay.visit_catalog()?;
    let path = character_state_path(state, owner);
    let snapshot = osfr_tools::game_store::read_snapshot(&path).ok()?;
    let saved = snapshot.gameplay?;
    let housing = saved.housing?;
    if snapshot.character.guid != owner || housing.lots.iter().any(|lot| lot.owner_guid != owner) {
        return None;
    }
    catalog.stored_visit_lots(&housing, &saved.inventory, house)
}

/// F874: mutual friends may enter a locked lot. Everyone else needs an unlocked lot
/// with an explicit grant or a current publication. Neither can override an ignore.
fn may_visit(
    lot: &LotSnapshot,
    visitor: u64,
    friends: Option<bool>,
    published: impl FnOnce() -> bool,
) -> bool {
    let Some(friends) = friends else {
        return false;
    };
    if lot.owner_guid == visitor {
        return false;
    }
    if friends || lot.locked {
        return friends;
    }
    lot.permissions.iter().any(|permission| {
        permission.guid == visitor && permission.level >= PERMISSION_CAN_VISIT
    }) || published()
}

/// 127/19 carries only a lot ID. Resolve generated IDs against the account roster and the
/// loaded property table, not by opening every character's save. A directory hit is only
/// a hint for a legacy ID; the save and access checks below still have to match.
fn stored_owner(
    gameplay: &Gameplay,
    accounts: &AccountStore,
    state: &Path,
    house: u64,
) -> Option<u64> {
    let catalog = gameplay.visit_catalog()?;
    let mut candidates = accounts
        .characters()
        .filter(|record| catalog.matches_house_id(record.guid, house));
    if let Some(record) = candidates.next() {
        return candidates.next().is_none().then_some(record.guid);
    }
    housing_directory::owner(state, house).or_else(|| gameplay.listed_house_owner())
}

/// 127/15 from the friends window: prompt the guest with the client's own 127/47, whose Accept
/// enters the house (127/19), and let gameplay save the visit permission. `child` is one message
/// of a bundle. `true`: refused here with a line to the owner, so this child must not run.
pub(super) fn invite(
    me: &mut Session,
    child: &[u8],
    world: &SharedWorld,
    sessions: &mut SessionMap,
) -> bool {
    if !child.windows(4).any(|w| w == [127, 0, 15, 0]) {
        return false;
    }
    let requests = me.gateway.application_requests(child).unwrap_or_default();
    let guest = requests.iter().find_map(|inner| match decode_request(inner) {
        Ok(Request::Invite { guest_guid }) => Some(guest_guid),
        _ => None,
    });
    let Some(guest) = guest else {
        return false;
    };
    let owner = me.character_guid;
    let lot = me.gateway.gameplay().and_then(|gameplay| {
        gameplay.own_house_lot(gameplay.visiting_house()?)
    });
    let blocked = world.social.ignores_either(owner, guest);
    let refusal = match (lot, party_routing::session_of(world, sessions, guest)) {
        (None, _) => "Go into your own house first, then invite a player.",
        (Some(lot), _) if lot.locked && !world.social.house_friends(owner, guest) => {
            "Your house is locked. Unlock it in the house options, then invite the player."
        }
        (Some(lot), Some(session)) if guest != owner && !blocked => {
            let mut security = world.security.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = security.house_invites.allow((owner, guest), Instant::now());
            drop(security);
            if !fresh {
                party_routing::tell(me, &osfr_tools::chat::system("You already invited that player."));
                return true;
            }
            let names = [owner, guest].map(|who| party_routing::name_of(world, who));
            let prompt = osfr_tools::party_planner::wire::invite(
                lot.lot_guid, owner, guest, &names[0], &names[1],
            );
            party_routing::tell(session, &prompt);
            // The client has no window that takes a visit permission back; the lock does it.
            let line = "Invitation sent. The player may come back while your house is unlocked. \
                Lock it in the house options to keep out everyone but your friends.";
            party_routing::tell(me, &osfr_tools::chat::system(line));
            return false;
        }
        _ => "That player cannot be invited right now.",
    };
    party_routing::tell(me, &osfr_tools::chat::system(refusal));
    true
}

/// Copy the lots the housing requests in `message` name, and the visitor may enter, into its
/// staged gateway.
pub(super) fn admit(
    staged: &mut Gateway,
    sessions: &SessionMap,
    world: &SharedWorld,
    message: &[u8],
    options: &Options,
) {
    // Every message passes here, most of them movement: decode only one that carries a 127/19 or
    // 127/14 (application payloads are verbatim slices of the message).
    let named = |w: &[u8]| w == [127, 0, 19, 0] || w == [127, 0, 14, 0];
    if !message.windows(4).any(named) {
        return;
    }
    let visitor = staged.state().guid;
    let Ok(requests) = staged.application_requests(message) else {
        return;
    };
    let Some(gameplay) = staged.gameplay_mut() else {
        return;
    };
    gameplay.expire_visit_passes();
    if world.social.profile(visitor).is_none() {
        return;
    }
    let accounts = LazyCell::new(|| AccountStore::load(options.account_store.as_ref()?).ok());
    let published = housing_directory::publications(&options.state);
    let selected = || sessions.values().filter(|session| session.selected_character);
    for inner in requests {
        let Some(catalog) = gameplay.visit_catalog() else {
            return;
        };
        let (owner, house, live) = match decode_request(&inner) {
            Ok(Request::Enter { house_guid }) if !catalog.has_own_lot(house_guid) => {
                let live = selected().find(|session| {
                    session
                        .gateway
                        .gameplay()
                        .and_then(Gameplay::visit_catalog)
                        .is_some_and(|service| service.has_own_lot(house_guid))
                });
                let Some(owner) = live.map(|s| s.character_guid).or_else(|| {
                    stored_owner(gameplay, accounts.as_ref()?, &options.state, house_guid)
                }) else {
                    continue;
                };
                (owner, Some(house_guid), live)
            }
            Ok(Request::RequestHouses { owner_guid }) if owner_guid != visitor => {
                let live = selected().find(|session| session.character_guid == owner_guid);
                (owner_guid, None, live)
            }
            _ => continue,
        };
        if owner == visitor || world.trade_recovery.contains_key(&owner) {
            continue;
        }
        let account = if let Some(session) = live {
            session.account_guid
        } else {
            // A selected owner with no such lot must not fall through to a stale disk copy.
            if world.active_sessions.contains_key(&owner)
                || selected().any(|session| session.character_guid == owner)
            {
                continue;
            }
            let Some(record) = accounts.as_ref().and_then(|store| store.character(owner)) else {
                continue;
            };
            record.owner_account_id
        };
        let friends = relationship(world, &options.state, owner, account, visitor);
        if friends.is_none() {
            continue;
        }
        let lots = if let Some(session) = live {
            let Some(source) = session.gateway.gameplay() else {
                continue;
            };
            match house {
                Some(guid) => source.own_house_lot(guid).into_iter().collect(),
                None => source.own_house_lots(),
            }
        } else {
            offline_lots(gameplay, &options.state, owner, house).unwrap_or_default()
        };
        for lot in lots {
            if lot.owner_guid == owner
                && may_visit(&lot, visitor, friends, || published(&lot, account))
            {
                gameplay.admit_foreign_lot(lot, visitor);
            }
        }
    }
}

/// After the message: keep only the copy of the lot the visitor is inside.
pub(super) fn settle(staged: &mut Gateway) {
    if let Some(gameplay) = staged.gameplay_mut() {
        gameplay.drop_unvisited_foreign_lots();
    }
}

/// After an owner's edit commits: replace each visitor's copy and send them the edit.
pub(super) fn fan_out(
    sessions: &mut SessionMap,
    owner: u64,
    broadcast: Option<HouseBroadcast>,
    world: &SharedWorld,
    options: &Options,
) {
    let Some(broadcast) = broadcast.filter(|edit| edit.lot.owner_guid == owner) else {
        return;
    };
    let Some(profile) = world.social.profile(owner) else {
        return;
    };
    let published = LazyCell::new(|| {
        housing_directory::publications(&options.state)(&broadcast.lot, profile.account_id)
    });
    for session in sessions.values_mut() {
        let visitor = session.character_guid;
        if visitor == owner || session.gateway.visiting_house() != Some(broadcast.house_guid) {
            continue;
        }
        let friends = relationship(world, &options.state, owner, profile.account_id, visitor);
        if !may_visit(&broadcast.lot, visitor, friends, || *published) {
            continue;
        }
        let Some(gameplay) = session.gateway.gameplay_mut() else {
            continue;
        };
        for packet in gameplay.visit_update(&broadcast, visitor) {
            if session
                .queue_shared_message(&wrap_application(&packet))
                .is_err()
            {
                event(json!({"event": "house_visit_send_refused", "session": session.id.0}));
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/common/gateway_reference.rs"]
mod gateway_reference;

#[cfg(test)]
mod tests {
    use super::super::tests::test_support::{self, Scratch};
    use super::*;
    use osfr_tools::account::{AccountFlags, SlotPolicy, create_character};
    use osfr_tools::housing::{LotPermission, SavedFixture};
    use osfr_tools::housing_native::InstanceList;
    use osfr_tools::housing_service::{FixtureConfig, HousingContent, HousingService, enter_failed};
    use osfr_tools::identity::NativeCreation;

    const OWNER: u64 = 1;
    const GUEST: u64 = 2;

    fn lot(locked: bool, permission: Option<i32>) -> LotSnapshot {
        LotSnapshot {
            owner_guid: OWNER,
            property_id: 1,
            lot_guid: 0xA,
            zone_id: 1,
            name_id: 1,
            max_fixtures: 1,
            max_landmarks: 0,
            count: 0,
            build_areas: Vec::new(),
            fixtures: Vec::new(),
            surfaces: Default::default(),
            permissions: (permission.into_iter())
                .map(|level| LotPermission { guid: GUEST, level })
                .collect(),
            locked,
            options: Default::default(),
        }
    }

    #[test]
    fn publication_and_explicit_grants_respect_locks_and_ignores() {
        assert!(may_visit(&lot(false, None), GUEST, Some(false), || true));
        assert!(
            !may_visit(&lot(false, None), GUEST, Some(false), || false),
            "a stranger"
        );
        assert!(
            may_visit(&lot(true, None), GUEST, Some(true), || false),
            "a friend, lock included"
        );
        assert!(
            may_visit(&lot(false, Some(1)), GUEST, Some(false), || false),
            "a visit permission"
        );
        assert!(
            !may_visit(&lot(true, Some(3)), GUEST, Some(false), || true),
            "a locked lot"
        );
        assert!(
            !may_visit(&lot(false, Some(0)), GUEST, Some(false), || false),
            "level 0"
        );
        assert!(
            !may_visit(&lot(false, Some(1)), GUEST, None, || true),
            "an ignore refuses all"
        );
        assert!(
            !may_visit(&lot(false, None), OWNER, Some(true), || true),
            "the owner"
        );
    }

    fn social(guid: u64, account: u64, first: &str) -> SocialLists {
        SocialLists::new(SocialIdentity {
            account_id: account,
            character_guid: guid,
            name: SocialName::new(first, "Fixture").unwrap(),
        })
        .unwrap()
    }

    #[test]
    fn cold_social_lookup_requires_mutual_friendship_and_fails_closed() {
        let scratch = Scratch::new("cold-house-social");
        let state = scratch.state();
        let path = social_path(&character_state_path(&state, OWNER));
        let mut world = SharedWorld::new();
        let mut guest = social(GUEST, 20, "Guest");
        let mut owner = social(OWNER, 10, "Owner");
        guest.friends.insert(OWNER, owner.name.clone());
        let guest_name = guest.name.clone();
        world.social.register(guest).unwrap();
        let lookup = |world: &SharedWorld| relationship(world, &state, OWNER, 10, GUEST);
        assert_eq!(lookup(&world), Some(false));
        assert!(!path.exists());
        owner.friends.insert(GUEST, guest_name.clone());
        owner.save(&path).unwrap();
        assert_eq!(lookup(&world), Some(true));
        assert!(world.social.profile(OWNER).is_none());
        assert_eq!(relationship(&world, &state, OWNER, 11, GUEST), None);

        owner.ignored.insert(GUEST, guest_name);
        owner.save(&path).unwrap();
        assert_eq!(lookup(&world), None);
        owner.ignored.clear();
        owner.save(&path).unwrap();
        let ignores = &mut world.social.profile_mut(GUEST).unwrap().ignored;
        ignores.insert(OWNER, owner.name.clone());
        assert_eq!(lookup(&world), None);
        world.social.profile_mut(GUEST).unwrap().ignored.clear();
        fs::write(path, b"damaged").unwrap();
        assert_eq!(lookup(&world), None);
    }

    #[test]
    fn offline_visit_rechecks_access_without_saving_or_recovering_the_owner() {
        if !test_support::bin_test_target("house_visits") {
            return;
        }
        let scratch = Scratch::new("offline-house");
        let reference = gateway_reference::Reference::new("1.910.1.530630", None);
        let mut options = test_support::options(scratch.state());
        options.content = Some(scratch.path().to_owned());
        options.reference.clone_from(&reference.directory);
        let accounts = scratch.path().join("accounts.json");
        let mut store = AccountStore::new();
        let account = store
            .create_account(
                [9; 32],
                AccountFlags::default(),
                SlotPolicy { max_characters: 1 },
            )
            .unwrap();
        let mut choices = [0; 21];
        for (slot, id) in [
            (0, 1), (1, 1), (2, 2), (5, 1), (7, 201), (8, 189), (9, 199), (20, 1),
        ] {
            choices[slot] = id;
        }
        let owner = create_character(
            &mut store,
            account,
            NativeCreation {
                first_name: "Alpha".into(),
                last_name: "Fixture".into(),
                temporary_first_name: String::new(),
                temporary_last_name: String::new(),
                choices,
            },
            &test_support::creator_resources(scratch.path()),
        )
        .guid;
        store.save(&accounts).unwrap();
        options.account_store = Some(accounts);
        let content = HousingContent::bundled().unwrap();
        fs::write(
            scratch.path().join("houses.json"),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
        let mut service =
            HousingService::with_content(FixtureConfig::capture_defaults(), content).unwrap();
        let house = service.grant_starter_lot(owner).unwrap();
        service.set_permission(owner, house, GUEST, 3).unwrap();
        let mut housing = service.state();
        let saved = &mut housing.lots[0];
        saved.fixtures.push(SavedFixture {
            fixture_guid: 101,
            house_guid: house,
            item_instance_id: 1,
            fixture_definition_id: service.config().rows[0].fixture_definition_id,
            transform: Default::default(),
            placed_by: owner,
        });
        saved.count = 1;

        let guest = CharacterState {
            guid: GUEST,
            ..gateway_reference::initial_state()
        };
        let mut gateway =
            Gateway::load_gameplay(&reference.directory, guest.clone(), scratch.path(), None)
                .unwrap();
        let actor = CharacterState {
            guid: owner,
            ..guest.clone()
        };
        let mut state = Gateway::load_gameplay(&reference.directory, actor.clone(), scratch.path(), None)
            .unwrap().gameplay().unwrap().state();
        state.housing = Some(housing);
        let path = character_state_path(&options.state, owner);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Neither a displaced envelope nor a lot owned by another character may be served.
        test_support::save_character(&path, &guest, &state);
        assert!(offline_lots(gateway.gameplay().unwrap(), &options.state, owner, None).is_none());
        fs::remove_file(&path).unwrap();
        state.housing.as_mut().unwrap().lots[0].owner_guid = GUEST;
        test_support::save_character(&path, &actor, &state);
        assert!(offline_lots(gateway.gameplay().unwrap(), &options.state, owner, None).is_none());
        fs::remove_file(&path).unwrap();
        state.housing.as_mut().unwrap().lots[0].owner_guid = owner;
        test_support::save_character(&path, &actor, &state);
        let original = fs::read(&path).unwrap();
        let mut world = SharedWorld::new();
        world.social.register(social(GUEST, 20, "Guest")).unwrap();
        let sessions = SessionMap::new();
        let request = |gateway: &mut Gateway, inner: &[u8]| {
            admit(gateway, &sessions, &world, &wrap_application(inner), &options);
            let outcome = gateway
                .gameplay_mut()
                .unwrap()
                .handle_in_world(inner, &guest, 1_000)
                .unwrap();
            settle(gateway);
            outcome
        };
        let mut list = vec![127, 0, 14, 0];
        list.extend(owner.to_le_bytes());
        list.extend(0u32.to_le_bytes());
        let listed = |gateway: &mut Gateway| {
            let out = request(gateway, &list);
            let packet = out
                .replies
                .iter()
                .find(|p| p.starts_with(&[127, 0, 39, 0]))
                .unwrap();
            InstanceList::decode(&packet[2..]).unwrap().records
        };
        assert_eq!(listed(&mut gateway)[0].instance_guid, house);
        let mut enter = vec![127, 0, 19, 0];
        enter.extend(house.to_le_bytes());
        enter.extend([0; 5]);
        let start = request(&mut gateway, &enter);
        assert!(start.scene_zoning.is_some());
        assert!(!start.replies.iter().any(|p| p.starts_with(&[127, 0, 40, 0])));
        let loaded = gateway
            .gameplay_mut()
            .unwrap()
            .initialize_world(&guest, 2_000)
            .unwrap();
        assert!(loaded.replies.iter().any(|p| p.starts_with(&[127, 0, 40, 0])));
        assert!(loaded.replies.iter().any(|p| p.starts_with(&[35, 0, 2, 0])));
        let edit = request(&mut gateway, &[127, 0, 6, 0, 1]);
        // Refused with a reason on screen. 127/53 would show the client's "lot is full" text.
        assert!(!edit.replies.is_empty());
        assert!(!edit.replies.iter().any(|p| p.starts_with(&[127, 0, 53, 0])));
        assert!(!edit.replies.iter().any(|p| p.starts_with(&[127, 0, 44, 0])));
        assert!(gateway.snapshot().gameplay.unwrap().housing.is_none());
        assert_eq!(fs::read(&path).unwrap(), original);

        // The owner signs in and relocks. Neither the retained pass nor an older, unlocked
        // file may outrank the selected session, even before the owner is world-ready.
        state.housing.as_mut().unwrap().lots[0].locked = true;
        let host = Gateway::load_gameplay(
            &reference.directory,
            actor.clone(),
            scratch.path(),
            Some(state.clone()),
        )
        .unwrap();
        let key = SessionKey {
            peer: "127.0.0.1:20001".parse().unwrap(),
            connection_id: 1,
        };
        let mut session = Session::new(
            SessionId(1),
            key.peer,
            SessionRequest {
                id: 1,
                crc_length: 3,
                buffer_size: 512,
            },
            &options,
            CRC_SEED,
            None,
            Some(&host),
        )
        .unwrap();
        session.selected_character = true;
        session.account_guid = account;
        let live = SessionMap::from([(key, session)]);
        admit(
            &mut gateway,
            &live,
            &world,
            &wrap_application(&enter),
            &options,
        );
        let denied = gateway
            .gameplay_mut()
            .unwrap()
            .handle_in_world(&enter, &guest, 3_000)
            .unwrap();
        assert!(denied.replies.contains(&enter_failed(1)));
        assert_eq!(fs::read(&path).unwrap(), original);

        // After owner logout the fresh save, not the old copy, still controls access.
        test_support::save_character(&path, &actor, &state);
        assert!(listed(&mut gateway).is_empty());
        assert!(request(&mut gateway, &enter).replies.contains(&enter_failed(1)));
        assert_eq!(gateway.visiting_house(), Some(house));
        let game = gateway.gameplay_mut().unwrap();
        assert_eq!(game.abandon_house_for_reconnect(), Some(guest.clone()));
        assert_eq!(game.visiting_house(), None);
        assert!(game.state().housing.is_none());

        // The backup is the unlocked save. A guest must not restore it over a broken save.
        fs::write(&path, b"damaged").unwrap();
        assert!(request(&mut gateway, &enter).replies.contains(&enter_failed(1)));
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
    }
}
