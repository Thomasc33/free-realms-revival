//! The gateway side of realm events (`osfr_tools::realm_events`): once a tick it tells them who
//! is where, what everyone did and which event enemies fell, and carries out the answer in the
//! public open world. A click on a board answers with the reader's tasks and goals, so nothing
//! needs typing; a click on an event's bell starts it, a host's `realm event start|stop <key>`
//! opens and closes one.
use super::*;
use osfr_tools::{
    chat,
    encounter::{KillFact, Rank, RealmStaging},
    guilds,
    quest_engine::QuestEvent,
    realm_events::{
        Content, Prop, STAGE_PREFIX, Done,
        ledger::Ledger,
        run::{Act, Moment, Out, Person, Runs},
    },
    startup_world::NpcSpawn,
    world::{InstanceKind, content_actor},
};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A board and a bell answer within this distance.
const BOARD_REACH_M: f32 = 12.0;
/// The realm's own actors never fight, so 10 Hz is plenty.
const TICK_MS: u64 = 100;
/// `OPEN_WORLD` as the membership and its field count instances.
const FIELD: i32 = 0;

/// `None` without `realm_events.json`: then nothing here runs.
pub(crate) type Shared = Option<Arc<Mutex<Realm>>>;

#[derive(Debug)]
pub(crate) struct Realm {
    content: Content,
    runs: Runs,
    ledger: Ledger,
    /// The event enemies that are up, and how they were put up.
    up: BTreeMap<u64, RealmStaging>,
    next_ms: u64,
    boards_up: bool,
    /// A host's button, done on the next tick.
    asked: Vec<WorldEventCommand>,
    /// Bells rung since: event and place.
    rung: Vec<(String, usize)>,
    /// Who chatted out loud since the last tick.
    noise: Vec<u64>,
    /// Club members who were shown the club's goal in their club window.
    greeted: BTreeSet<u64>,
}

fn lock(realm: &Mutex<Realm>) -> MutexGuard<'_, Realm> {
    realm.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn load(directory: &Path, options: &Options) -> Shared {
    let refuse = |reason: String| {
        event(json!({"event": "realm_events_refused", "reason": reason}));
        None
    };
    let content = match Content::load(directory) {
        Ok(content) => content?,
        Err(error) => return refuse(error.to_string()),
    };
    let Some(store) = options.account_store.as_deref() else {
        return refuse("realm events need an account store to pay from".into());
    };
    match Ledger::load(store) {
        Ok(ledger) => Some(Arc::new(Mutex::new(Realm {
            content,
            runs: Runs::new(osfr_tools::client_areas::unix_now_ms()),
            ledger,
            up: BTreeMap::new(),
            next_ms: 0,
            boards_up: false,
            asked: Vec::new(),
            rung: Vec::new(),
            noise: Vec::new(),
            greeted: BTreeSet::new(),
        }))),
        Err(error) => refuse(error.to_string()),
    }
}

/// The calendar's running events, and in the public open world the event enemies that are up.
pub(crate) fn running_events(world: &SharedWorld, instance: i32) -> BTreeSet<String> {
    let mut running = client_area_routing::running_events(world);
    if let Some(realm) = world.realm.as_ref().filter(|_| instance == FIELD) {
        running.extend(lock(realm).up.keys().map(|guid| format!("{STAGE_PREFIX}{guid}")));
    }
    running
}

/// A host's `realm event start|stop`: `None` leaves the key to `world_events.json`.
pub(super) fn command(world: &SharedWorld, command: &WorldEventCommand) -> Option<String> {
    let mut realm = lock(world.realm.as_ref()?);
    let (WorldEventCommand::Start(key) | WorldEventCommand::Stop(key)) = command;
    let title = realm.content.event(key)?.title.clone();
    let answer = match (command, realm.runs.is_live(key)) {
        (WorldEventCommand::Start(_), true) => return Some(format!("{title} is already running.")),
        (WorldEventCommand::Stop(_), false) => return Some(format!("{title} is not running.")),
        (WorldEventCommand::Start(_), false) => {
            match realm.content.event(key).and_then(|event| realm.runs.crowded_out(&realm.content, event)) {
                Some(other) => return Some(format!("{title} has no room while {other} is running there.")),
                None => format!("{title} begins."),
            }
        }
        (WorldEventCommand::Stop(_), true) => format!("{title} stops."),
    };
    realm.asked.push(command.clone());
    Some(answer)
}

/// `guid` said something aloud, typed or from the quick chat: noise, for a foe that minds it.
pub(crate) fn noise(world: &SharedWorld, guid: u64, channel: ChatChannel) {
    if let Some(realm) = &world.realm
        && matches!(channel, ChatChannel::Say | ChatChannel::Yell | ChatChannel::Area)
    {
        lock(realm).noise.push(guid);
    }
}

/// A bell's event and the index of its place, of the scene key `bell/<event>/<place>`.
fn bell_of(scene: &str) -> Option<(&str, usize)> {
    let (event, place) = scene.strip_prefix("bell/")?.split_once('/')?;
    Some((event, place.parse().ok()?))
}

/// A click on a board, a bell, or on an event's actor (which has nothing to say). `None`: not ours.
pub(super) fn click(world: &SharedWorld, session: &Session, target: u64) -> Option<Vec<Vec<u8>>> {
    let (scene, _) = world.world_events.scene_of(target)?;
    let scene = scene.strip_prefix(STAGE_PREFIX)?;
    let mut realm = lock(world.realm.as_ref()?);
    let near = |spot: [f32; 3]| world.players.get(session.id).is_some_and(|player| {
        let [x, _, z] = [0, 1, 2].map(|axis| player.position[axis] - spot[axis]);
        player.zone == OPEN_WORLD && x.hypot(z) <= BOARD_REACH_M
    });
    if let Some((key, place)) = bell_of(scene) {
        let event = realm.content.event(key)?;
        if !event.places.get(place).and_then(|p| p.bell).is_some_and(near) {
            return Some(Vec::new());
        }
        let answer = if realm.runs.is_live(key) {
            Some(format!("{} is already running.", event.title))
        } else if let Some(other) = realm.runs.beside(&realm.content, event, place) {
            Some(format!("{other} is running here. Ring again when it is over!"))
        } else {
            event.bell_waits(realm.ledger.slots(), local_ms(world, osfr_tools::client_areas::unix_now_ms()))
        };
        if answer.is_none() {
            realm.rung.push((key.to_owned(), place));
        }
        return Some(answer.iter().map(|line| chat::system(line)).collect());
    }
    let board = realm.content.boards.iter().find(|b| scene.strip_prefix("board/") == Some(&b.key));
    if !board.is_some_and(|board| near(board.prop.position)) {
        return Some(Vec::new());
    }
    let person = person(world, session, None);
    let mut lines = realm.ledger.read(&realm.content, &person, today(world));
    lines.extend(realm.runs.titles(&realm.content).iter().map(|title| format!("Right now: {title}!")));
    Some(lines.iter().map(|line| chat::system(line)).collect())
}

/// The realm's own clock, as its calendar goes.
fn local_ms(world: &SharedWorld, unix_ms: u64) -> u64 {
    unix_ms.saturating_add_signed(i64::from(world.client_areas.utc_offset_minutes()) * 60_000)
}

fn today(world: &SharedWorld) -> i64 {
    world.client_areas.local_minute(osfr_tools::client_areas::unix_now_ms()).div_euclid(1_440)
}

fn person(world: &SharedWorld, session: &Session, kind: Option<&InstanceKind>) -> Person {
    let guid = session.character_guid;
    let level = world.public_looks.get(&guid).and_then(|look| {
        look.profiles.iter().find(|(id, _)| *id == look.active_profile).map(|(_, rank)| *rank)
    });
    let zone = world.players.get(session.id).map(|player| player.zone);
    Person {
        guid,
        account: session.account_guid,
        club: world.guilds.store().guild_guid_for(guid).unwrap_or(0),
        level: level.and_then(|rank| u32::try_from(rank).ok()).unwrap_or(1),
        // A hidden referee is no player to count.
        at: (zone == Some(OPEN_WORLD) && !world.players.is_hidden(guid)).then(|| session.gateway.state().position),
        lot: matches!(kind, Some(InstanceKind::House { .. } | InstanceKind::Party { .. })),
    }
}

pub(crate) fn tick(server: &mut Server, now_ms: u64, unix_ms: u64) {
    let Some(shared) = server.world.realm.clone() else {
        return;
    };
    let mut realm = lock(&shared);
    let realm = &mut *realm;
    if now_ms < realm.next_ms {
        return;
    }
    realm.next_ms = now_ms + TICK_MS;
    if !std::mem::replace(&mut realm.boards_up, true) {
        for board in &realm.content.boards {
            let key = format!("{STAGE_PREFIX}board/{}", board.key);
            server.world.world_events.scene(key, vec![spawn(&board.prop, true)], 0, 0, now_ms);
        }
        for event in &realm.content.events {
            let Some(bell) = &event.bell else { continue };
            for (index, spot) in event.places.iter().enumerate().filter_map(|(i, p)| Some((i, p.bell?))) {
                let key = format!("{STAGE_PREFIX}bell/{}/{index}", event.key);
                let prop = Prop { position: spot, ..bell.prop.clone() };
                server.world.world_events.scene(key, vec![spawn(&prop, true)], 0, 0, now_ms);
            }
        }
    }
    let mut people = Vec::new();
    let mut deeds: Vec<(u64, Done)> = Vec::new();
    for session in server.sessions.values_mut() {
        if !session.selected_character || !session.gateway.is_world_loaded() {
            continue;
        }
        let done = session.gateway.gameplay_mut().map(|game| game.take_deeds()).unwrap_or_default();
        deeds.extend(done.into_iter().map(|done| (session.character_guid, done)));
        let place = server.membership.player_location(session.character_guid);
        let kind = place.and_then(|at| server.membership.instance(at.instance_id)).map(|i| &i.kind);
        people.push(person(&server.world, session, kind));
    }
    let (mut fallen, mut hitters, mut struck) = (Vec::new(), BTreeMap::new(), Vec::new());
    if !realm.up.is_empty()
        && let Some(field) = server.membership.field_mut(FIELD)
    {
        field.restage_realm_enemies(&realm.up);
        (fallen, hitters, struck) = (field.take_realm_fallen(), field.realm_hitters(), field.take_realm_struck());
    }
    let mut noise = std::mem::take(&mut realm.noise);
    noise.extend(server.world.boomboxes.owners());
    let seasons = client_area_routing::running_events(&server.world);
    let moment = Moment {
        now_ms,
        // Slots follow the realm's own clock.
        unix_ms: local_ms(&server.world, unix_ms),
        people: &people,
        deeds: &deeds,
        noise: &noise,
        struck: &struck,
        fallen: &fallen,
        hitters,
        seasons: &seasons,
    };
    let mut out = Out::default();
    for command in std::mem::take(&mut realm.asked) {
        match command {
            WorldEventCommand::Start(key) => realm.runs.open(&realm.content, &key, None, &moment, &mut out),
            WorldEventCommand::Stop(key) => realm.runs.close(&realm.content, &key, &mut out),
        };
    }
    for (key, place) in std::mem::take(&mut realm.rung) {
        realm.runs.ring(&realm.content, &key, place, &moment, &mut out);
    }
    let more = realm.runs.tick(&realm.content, realm.ledger.slots(), &moment);
    out.acts.extend(more.acts);
    for finished in &more.finished {
        event(json!({"event": "realm_event_ended", "key": finished.event, "id": finished.id,
            "won": finished.won, "helpers": finished.helpers.len()}));
        for (account, text) in realm.ledger.finish(&realm.content, finished) {
            let to = people.iter().filter(|p| p.account == account).map(|p| p.guid).collect();
            out.acts.push(Act::Tell { to, text, loud: false });
        }
        let kind = realm.content.event(&finished.event).map_or(0, |event| event.quest_kind);
        if finished.won && kind > 0 {
            for person in finished.helpers.values() {
                credit_quests(server, person.guid, kind, now_ms);
            }
        }
    }
    let day = today(&server.world);
    let by_player = deeds.iter().filter_map(|(guid, done)| {
        people.iter().find(|p| p.guid == *guid).map(|p| (p.clone(), done.clone()))
    });
    for (who, done) in by_player.chain(more.deeds) {
        for (reader, text) in realm.ledger.count(&realm.content, &who, &done, day) {
            let to = people.iter().filter(|p| reader.is_none_or(|account| p.account == account));
            out.acts.push(Act::Tell { to: to.map(|p| p.guid).collect(), loud: text.ends_with("done!"), text });
        }
    }
    greet_clubs(server, realm, &people, day);
    for act in out.acts {
        carry_out(server, &mut realm.up, act, now_ms);
    }
    if let Err(error) = realm.ledger.settle(now_ms) {
        event(json!({"event": "realm_ledger_save_failed", "reason": error.to_string()}));
    }
}

/// The club window's message line shows the club's weekly goal, as long as the club has written
/// no message of its own. Only shown, never stored: the club's message stays theirs.
fn greet_clubs(server: &mut Server, realm: &mut Realm, people: &[Person], day: i64) {
    realm.greeted.retain(|guid| people.iter().any(|p| p.guid == *guid && p.club != 0));
    for person in people.iter().filter(|p| p.club != 0) {
        let blank = (server.world.guilds.store().guild(person.club)).is_some_and(|club| club.motd.trim().is_empty());
        if !blank || !realm.greeted.insert(person.guid) {
            continue;
        }
        if let Some(line) = realm.ledger.club_line(&realm.content, person, day) {
            let message = guilds::motd_message(person.guid, person.club, &line);
            send(server, &[person.guid], &message.bytes);
        }
    }
}

/// The helper's own quests count the event as one `defeat` of `kind`, saved like a group's credit.
fn credit_quests(server: &mut Server, guid: u64, kind: u32, now_ms: u64) {
    let Some(key) = group_arena::key_of(server, guid) else {
        return;
    };
    let fact = KillFact {
        kind,
        guid: 0,
        rank: Rank::Normal,
        tags: Vec::new(),
        zone: OPEN_WORLD.zone_id,
        area: None,
        fight: None,
        solo: false,
        job: 0,
        ability: None,
        item: None,
    };
    group_arena::group_play::give(server, key, QuestEvent::Kill { fact }, now_ms);
}

fn send(server: &mut Server, to: &[u64], inner: &[u8]) {
    let bytes = wrap_application(inner);
    for session in server.sessions.values_mut().filter(|s| to.contains(&s.character_guid)) {
        if let Err(error) = session.queue_shared_message(&bytes) {
            event(json!({"event": "realm_line_refused", "character": session.character_guid,
                "reason": error.to_string()}));
        }
    }
}

fn spawn(prop: &Prop, click: bool) -> NpcSpawn {
    let [x, y, z] = prop.position;
    NpcSpawn {
        model_id: prop.model_id,
        npc_name: prop.name.clone(),
        hide_nameplate: u8::from(prop.name.is_empty()),
        texture_alias: prop.texture_alias.clone(),
        tint_alias: prop.tint_alias.clone(),
        position: [x, y, z, 1.0],
        rotation: [prop.heading.sin(), 0.0, prop.heading.cos(), 0.0],
        scale: prop.scale.unwrap_or(1.0),
        animation_id: if prop.animation > 0 { prop.animation } else { 1 },
        is_interactable: u8::from(click),
        ..content_actor()
    }
}

fn carry_out(server: &mut Server, up: &mut BTreeMap<u64, RealmStaging>, act: Act, now_ms: u64) {
    let events = &mut server.world.world_events;
    let field = server.membership.field_mut(FIELD);
    let packets = match act {
        Act::Tell { to, text, loud } => {
            let line = if loud { chat::broadcast(&text) } else { chat::system(&text) };
            return send(server, &to, &line);
        }
        Act::Show { key, props, music_area, poof } => {
            let spawns = props.iter().map(|prop| spawn(prop, false)).collect();
            events.scene(key, spawns, poof, music_area, now_ms);
            return;
        }
        Act::Hide { key } => {
            events.stop(&key);
            return;
        }
        Act::Effect { key, index, effect } => return events.effect(&key, index, effect),
        Act::Animate { key, index, animation } => return events.pose(&key, index, animation),
        Act::Speak { key, index, name, text } => {
            return events.show(&key, index, |guid, at| {
                social_chat::actor_line(guid, &name, &text, at).unwrap_or_else(|| chat::system(&text))
            });
        }
        Act::Stage { guid, level, hit_level, health, hit } => {
            if let Some(field) = field {
                let how = RealmStaging { level, hit_level, health, hit };
                field.stage_realm_enemy(guid, how);
                up.insert(guid, how);
            }
            return;
        }
        Act::Clear { guid } => {
            if let Some(field) = field {
                field.clear_realm_enemy(guid);
            }
            up.remove(&guid);
            return;
        }
        Act::Grow { guid, health } => {
            if let Some(how) = up.get_mut(&guid) {
                how.health = how.health.max(health);
            }
            field.map(|f| f.grow_realm_enemy(guid, health))
        }
        Act::Startle { guid, share, who } => field.map(|f| f.startle_realm_enemy(guid, share, who)),
    };
    server.membership.queue_field_packets(FIELD, packets.unwrap_or_default());
}
