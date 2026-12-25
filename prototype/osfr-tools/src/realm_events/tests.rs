//! The shipped pack is the fixture: what it says must load, scale, start over and pay once.
use super::{ledger::Ledger, run::*, *};

const PACK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packs/plus-events-lively-days/server");

fn pack() -> Content {
    Content::load(Path::new(PACK)).unwrap().unwrap()
}

fn person(guid: u64, at: [f32; 3]) -> Person {
    Person { guid, account: guid, level: 5, at: Some(at), ..Person::default() }
}

struct Table {
    content: Content,
    runs: Runs,
    now: u64,
    people: Vec<Person>,
    deeds: Vec<(u64, Done)>,
    fallen: Vec<(u64, BTreeSet<u64>)>,
    noise: Vec<u64>,
    struck: Vec<(u64, u64)>,
}

impl Table {
    /// `key` opened by a host with `count` players at its first place.
    fn at(key: &str, count: u64) -> Self {
        let mut content = pack();
        let event = content.events.iter_mut().find(|event| event.key == key).unwrap();
        event.places.truncate(1);
        let at = event.places[0].position;
        let mut table = Self {
            content,
            runs: Runs::new(1),
            now: 1_000_000,
            people: (1..=count).map(|guid| person(guid, at)).collect(),
            deeds: Vec::new(),
            fallen: Vec::new(),
            noise: Vec::new(),
            struck: Vec::new(),
        };
        let seasons = BTreeSet::new();
        let mut out = Out::default();
        let moment = Moment {
            now_ms: table.now, unix_ms: 0, people: &[], deeds: &[], noise: &[], struck: &[], fallen: &[],
            hitters: BTreeMap::new(), seasons: &seasons,
        };
        assert!(table.runs.open(&table.content, key, None, &moment, &mut out));
        table
    }

    fn event(&self, key: &str) -> &Event {
        self.content.event(key).unwrap()
    }

    /// One tick `ms` later; no rotation runs, so a slot never opens beside the test.
    fn tick(&mut self, ms: u64) -> Out {
        self.now += ms;
        let seasons = BTreeSet::new();
        let mut content = self.content.clone();
        content.rotations.clear();
        let out = self.runs.tick(&content, &BTreeMap::new(), &Moment {
            now_ms: self.now,
            unix_ms: 0,
            people: &self.people,
            deeds: &std::mem::take(&mut self.deeds),
            noise: &std::mem::take(&mut self.noise),
            struck: &std::mem::take(&mut self.struck),
            fallen: &std::mem::take(&mut self.fallen),
            hitters: BTreeMap::new(),
            seasons: &seasons,
        });
        out
    }
}

fn staged(out: &Out) -> Vec<(u64, f32)> {
    out.acts.iter().filter_map(|act| match act {
        Act::Stage { guid, health, .. } => Some((*guid, *health)),
        _ => None,
    }).collect()
}

#[test]
fn a_folder_without_the_file_has_no_events() {
    let empty = std::env::temp_dir().join("osfr-realm-events-none");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(Content::load(&empty).unwrap().is_none());
}

#[test]
fn the_boss_is_as_strong_as_its_helpers_and_pays_each_of_them_once() {
    let one = staged(&Table::at("big_quiet", 1).tick(100));
    let mut crowd = Table::at("big_quiet", 20);
    let many = staged(&crowd.tick(100));
    assert_eq!(one, many, "nobody helped yet");
    for _ in 0..2 {
        crowd.deeds.extend((1..=10).map(|guid| (guid, Done::new(Deed::Emote, 145, 1))));
        let out = crowd.tick(3_000);
        let grown = out.acts.iter().find_map(|act| match act {
            Act::Grow { health, .. } => Some(*health),
            _ => None,
        });
        if let Some(health) = grown {
            assert_eq!(health, crowd.event("big_quiet").bodies()[0].row.health_for(10));
        }
        assert_eq!(grown.is_some(), crowd.now < 1_005_000, "the same ten make it no stronger");
    }
    crowd.fallen.push((many[0].0, (1..=10).collect()));
    let out = crowd.tick(100);
    let [end] = &out.finished[..] else { panic!("it ends with its boss") };
    assert!(end.won);
    assert_eq!(end.helpers.len(), 10);
    assert!(out.acts.iter().any(|act| matches!(act, Act::Clear { guid } if *guid == many[0].0)));
}

#[test]
fn who_only_sits_at_home_neither_hardens_the_loudest_day_nor_hears_much_of_it() {
    let mut table = Table::at("loudest_day", 1);
    let idle = 2..=12;
    table.people.extend(idle.clone().map(|guid| Person { at: None, lot: true, ..person(guid, [0.0; 3]) }));
    let calls = match &table.event("loudest_day").goal {
        EventGoal::Leader(leader) => leader.calls.clone(),
        _ => unreachable!(),
    };
    let (mut heard, mut screen, mut won) = (Vec::new(), 0, false);
    for _ in 0..8 * 17 {
        // The one who came does whatever was called.
        table.deeds.extend(calls.iter().map(|call| (1, Done::new(Deed::Emote, call.phrase_ids[0], 1))));
        let out = table.tick(1_000);
        for act in &out.acts {
            let Act::Tell { to, text, loud } = act else { continue };
            heard.extend(to.contains(&2).then(|| (text.clone(), *loud)));
            assert!(!loud || !to.iter().any(|guid| idle.contains(guid)), "{text}");
            screen += u32::from(*loud && to.contains(&1));
        }
        won |= out.finished.first().is_some_and(|end| end.won);
    }
    assert!(won, "eight answers are enough for one");
    assert_eq!(heard.len(), 3, "the start, the half and the end: {heard:?}");
    assert!(screen >= 7, "who helps reads the calls on the screen");
}

#[test]
fn nothing_starts_within_reach_of_a_running_event() {
    let content = pack();
    let seasons = BTreeSet::new();
    let moment = |ms: u64| Moment {
        now_ms: ms, unix_ms: ms, people: &[], deeds: &[], noise: &[], struck: &[], fallen: &[],
        hitters: BTreeMap::new(), seasons: &seasons,
    };
    let (none, mut out) = (BTreeMap::new(), Out::default());
    // A slot of the Big Quiet, minutes after someone let the cupcakes out on the same meadow.
    let slot = 30 * 60_000 * 103;
    let mut runs = Runs::new(1);
    let cupcakes = content.event("cupcake_stampede").unwrap();
    assert!(runs.ring(&content, &cupcakes.key, 1, &moment(slot - 60_000), &mut out));
    let quiet = content.event("big_quiet").unwrap();
    assert_eq!(runs.beside(&content, quiet, 0), Some(&*cupcakes.title), "the bell says so");
    assert!(!runs.ring(&content, "big_quiet", 0, &moment(slot - 60_000), &mut out));
    for second in 0..900 {
        runs.tick(&content, &none, &moment(slot + second * 1000));
    }
    assert!(!runs.is_live(&cupcakes.key));
    assert!(!runs.is_live("big_quiet"), "it waits for its next turn");
    assert!(runs.ring(&content, "big_quiet", 0, &moment(slot + 900_000), &mut out), "its bell rings again");
    assert!(runs.open(&content, &cupcakes.key, None, &moment(slot + 900_000), &mut out), "the other field is free");
    assert!(runs.titles(&content).iter().any(|title| title.ends_with(&cupcakes.places[0].name)));
}

#[test]
fn a_player_who_only_cheers_scares_the_boss_and_helped() {
    let mut table = Table::at("big_quiet", 1);
    table.tick(100);
    let cheer = |t: &mut Table| {
        t.deeds.push((1, Done::new(Deed::Emote, 145, 1)));
        t.tick(100).acts.iter().filter(|act| matches!(act, Act::Startle { .. })).count()
    };
    assert_eq!((cheer(&mut table), cheer(&mut table)), (1, 0), "a second emote at once counts for nothing");
    table.now += 900_000;
    assert!(table.tick(100).finished[0].helpers.contains_key(&1));
}

#[test]
fn the_big_quiet_minds_any_noise_and_no_hit() {
    let mut table = Table::at("big_quiet", 2);
    let boss = staged(&table.tick(100))[0].0;
    let hint = table.event("big_quiet").bodies()[0].row.only_noise.clone().unwrap();
    let mut hints = 0;
    for _ in 0..150 {
        table.struck.push((boss, 1));
        let out = table.tick(100);
        hints += out.acts.iter().filter(|act| matches!(act, Act::Tell { to, text, .. } if *text == hint && *to == [1])).count();
        assert!(!out.acts.iter().any(|act| matches!(act, Act::Startle { .. })));
    }
    assert_eq!(hints, 2, "15 seconds of hitting");
    table.noise.extend([2, 2]);
    let scared: Vec<u64> = table.tick(100).acts.iter().filter_map(|act| match act {
        Act::Startle { who, .. } => Some(*who),
        _ => None,
    }).collect();
    assert_eq!(scared, [2], "chat and music count like an emote");
    table.now += 900_000;
    assert_eq!(table.tick(100).finished[0].helpers.keys().copied().collect::<Vec<_>>(), [2]);
}

#[test]
fn every_event_has_a_bell_that_rings_once_an_hour_where_it_stands() {
    let content = pack();
    let seasons = BTreeSet::new();
    let hour = 60_000 * 60;
    let moment = |ms: u64| Moment {
        now_ms: ms, unix_ms: ms, people: &[], deeds: &[], noise: &[], struck: &[], fallen: &[],
        hitters: BTreeMap::new(), seasons: &seasons,
    };
    for event in &content.events {
        assert!(event.places.iter().all(|place| place.bell.is_some()), "{}", event.key);
        let place = event.places.len() - 1;
        let mut runs = Runs::new(1);
        assert!(runs.ring(&content, &event.key, place, &moment(hour), &mut Out::default()));
        assert!(runs.titles(&content)[0].ends_with(&event.places[place].name));
        assert!(!runs.ring(&content, &event.key, place, &moment(hour), &mut Out::default()), "it runs");
        let mut quiet = content.clone();
        quiet.rotations.clear();
        let out = runs.tick(&quiet, &BTreeMap::new(), &moment(hour + u64::from(event.length_s) * 1000));
        let (name, minute) = out.finished[0].slot.clone().unwrap();
        let slots = BTreeMap::from([(name, minute)]);
        assert!(event.bell_waits(&BTreeMap::new(), hour).is_none());
        assert!(event.bell_waits(&slots, 2 * hour - 1).unwrap().contains('1'));
        assert!(event.bell_waits(&slots, 2 * hour).is_none());
    }
}

#[test]
fn when_everyone_leaves_it_starts_over_with_nothing_left_behind() {
    let mut table = Table::at("big_quiet", 3);
    let boss = staged(&table.tick(100))[0].0;
    let here = std::mem::take(&mut table.people);
    table.tick(100);
    let out = table.tick(76_000);
    assert!(out.acts.iter().any(|act| matches!(act, Act::Clear { guid } if *guid == boss)));
    assert!(staged(&table.tick(100)).is_empty(), "it waits for someone to come");
    table.people = here[..1].to_vec();
    let fresh = staged(&table.tick(100));
    assert_eq!(fresh.len(), 1);
    assert!(fresh[0].1 <= table.event("big_quiet").bodies()[0].row.health_for(1), "as strong as for one again");
}

#[test]
fn cupcakes_are_caught_by_walking_and_every_scene_is_taken_down() {
    let mut table = Table::at("cupcake_stampede", 1);
    let (mut up, mut finished) = (BTreeMap::new(), None);
    for _ in 0..400 {
        let out = table.tick(1_000);
        for act in out.acts {
            match act {
                Act::Show { key, props, .. } => {
                    up.insert(key, props.first().map(|prop| prop.position));
                }
                Act::Hide { key } => {
                    up.remove(&key);
                }
                _ => {}
            }
        }
        if let Some(end) = out.finished.into_iter().next() {
            finished = Some(end);
            break;
        }
        if let Some(at) = up.values().flatten().next() {
            table.people[0].at = Some(*at);
        }
    }
    assert!(finished.unwrap().won);
    assert!(up.is_empty(), "{up:?}");
}

#[test]
fn the_porter_sees_who_moves_and_nobody_who_stands() {
    let mut table = Table::at("porters_nap", 2);
    let centre = table.people[0].at.unwrap();
    let mut told: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let (mut asleep, mut won) = (false, false);
    let s = match &table.event("porters_nap").goal {
        EventGoal::Sneak(s) => s.clone(),
        _ => unreachable!(),
    };
    for step in 0..6_000 {
        // Player 2 never stops; player 1 stands still through a look, then walks while he sleeps.
        table.people[1].at = Some([centre[0] + (step % 10) as f32, centre[1], centre[2] + 5.0]);
        if asleep && told.get(&2).is_some_and(|lines| lines.contains(&s.seen)) {
            let far = told.get(&1).and_then(|lines| lines.last()).is_some_and(|line| *line == s.got);
            table.people[0].at = Some([centre[0] + if far { s.home_m + 1.0 } else { 0.0 }, centre[1], centre[2]]);
        }
        let out = table.tick(100);
        for act in &out.acts {
            match act {
                Act::Animate { animation, .. } => asleep = *animation == s.asleep.animation,
                Act::Tell { to, text, .. } => to.iter().for_each(|guid| told.entry(*guid).or_default().push(text.clone())),
                _ => {}
            }
        }
        if let Some(end) = out.finished.first() {
            won = end.won;
            break;
        }
    }
    assert!(won);
    assert!(!told[&1].contains(&s.seen), "{:?}", told[&1]);
    assert!(told[&2].contains(&s.seen));
}

#[test]
fn a_restart_pays_what_is_owed_and_nobody_twice() {
    let folder = std::env::temp_dir().join(format!("osfr-realm-ledger-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let store = folder.join("accounts.json");
    let content = pack();
    let helper = person(7, [0.0; 3]);
    let end = Finished {
        event: "big_quiet".into(),
        id: "big_quiet/around_the_realm/9".into(),
        slot: Some(("around_the_realm".into(), 9)),
        won: true,
        began: 100,
        helpers: BTreeMap::from([(7, helper.clone())]),
    };
    let gifts = || crate::gifts::load(&crate::gifts::box_path(&store, 7)).unwrap().pending.len();
    let mut ledger = Ledger::load(&store).unwrap();
    ledger.finish(&content, &end);
    ledger.settle(1).unwrap();
    assert_eq!(gifts(), 1);

    // The machine dies after the gift was delivered and before the ledger knew.
    let mut again = Ledger::load(&store).unwrap();
    assert_eq!(again.slots()["around_the_realm"], 9, "the slot does not open a second time");
    again.finish(&content, &end);
    again.settle(1).unwrap();
    assert_eq!(gifts(), 1);

    // A weekly goal keeps its count over a restart and pays its helper once.
    let goal = content.realm_goals.iter().position(|goal| goal.key == "good_noise").unwrap() as i64;
    let day = (0..60).find(|day| (day + 3) / 7 % content.realm_goals.len() as i64 == goal).unwrap();
    let mut ledger = again;
    let mut reached = 0;
    for number in 0..80 {
        let lines = ledger.count(&content, &helper, &Done::new(Deed::Emote, 145, 1), day);
        reached += lines.iter().filter(|(to, text)| to.is_none() && text.contains("Together")).count();
        ledger.settle(1_000_000 * (number + 1)).unwrap();
        ledger = Ledger::load(&store).unwrap();
    }
    assert_eq!(reached, 1);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_failed_save_after_the_delivery_is_tried_again() {
    let folder = std::env::temp_dir().join(format!("osfr-realm-unsaved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let store = folder.join("accounts.json");
    let gift_box = crate::gifts::box_path(&store, 7);
    let gifts = || crate::gifts::load(&gift_box).unwrap().pending.len();
    // A folder where a file belongs: the box cannot be read, so the pay is written down and waits.
    std::fs::create_dir_all(&gift_box).unwrap();
    let mut ledger = Ledger::load(&store).unwrap();
    ledger.finish(&pack(), &Finished {
        event: "big_quiet".into(),
        id: "big_quiet/host/9".into(),
        slot: None,
        won: true,
        began: 100,
        helpers: BTreeMap::from([(7, person(7, [0.0; 3]))]),
    });
    ledger.settle(1).unwrap();
    std::fs::remove_dir(&gift_box).unwrap();

    // Now the gift arrives, but the book cannot be replaced.
    let (book, aside) = (store.with_file_name("realm-events.json"), folder.join("aside"));
    std::fs::rename(&book, &aside).unwrap();
    std::fs::create_dir(&book).unwrap();
    assert!(ledger.settle(100_000).is_err());
    assert_eq!(gifts(), 1);
    std::fs::remove_dir(&book).unwrap();
    std::fs::rename(&aside, &book).unwrap();

    // The disk works again, the player claims the gift, the server restarts.
    ledger.settle(200_000).unwrap();
    std::fs::remove_file(&gift_box).unwrap();
    Ledger::load(&store).unwrap().settle(1).unwrap();
    assert_eq!(gifts(), 0, "the book on disk owes nothing");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_event_pays_once_an_hour_and_its_sparkler_once_for_good() {
    let folder = std::env::temp_dir().join(format!("osfr-realm-hour-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let store = folder.join("accounts.json");
    let content = pack();
    let mut refused = Vec::new();
    for (began, account) in [(1_000, 7), (1_059, 7), (1_059, 8), (1_060, 7)] {
        // A restart between any two of them.
        let mut ledger = Ledger::load(&store).unwrap();
        let lines = ledger.finish(&content, &Finished {
            event: "loudest_day".into(),
            id: format!("loudest_day/host/{began}"),
            slot: None,
            won: true,
            began,
            helpers: BTreeMap::from([(account, person(account, [0.0; 3]))]),
        });
        refused.extend(lines.iter().map(|(account, _)| (began, *account)));
        ledger.settle(1).unwrap();
    }
    assert_eq!(refused, [(1_059, 7)], "and it is told");
    let gifts = |account| crate::gifts::load(&crate::gifts::box_path(&store, account)).unwrap().pending;
    let sparklers = |account| gifts(account).iter().map(|gift| gift.items.iter().any(|item| item.0 == 15920)).collect::<Vec<_>>();
    assert_eq!((sparklers(7), sparklers(8)), (vec![true, false], vec![true]));
    assert!(gifts(7).iter().all(|gift| gift.coins == 150));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_slot_opens_once_and_again_after_a_restart_only_while_it_was_not_finished() {
    let content = pack();
    let seasons = BTreeSet::new();
    let people = [person(1, [0.0; 3])];
    let moment = |minute: u64| Moment {
        now_ms: minute * 60_000, unix_ms: minute * 60_000, people: &people, deeds: &[], noise: &[], struck: &[], fallen: &[],
        hitters: BTreeMap::new(), seasons: &seasons,
    };
    let live = |closed: &BTreeMap<String, u64>, minute| {
        let mut runs = Runs::new(1);
        runs.tick(&content, closed, &moment(minute));
        content.events.iter().filter(|event| runs.is_live(&event.key)).count()
    };
    assert_eq!(live(&BTreeMap::new(), 30 * 100 + 1), 1);
    assert_eq!(live(&BTreeMap::from([("around_the_realm".into(), 100)]), 30 * 100 + 1), 0);
    assert_eq!(live(&BTreeMap::new(), 30 * 100 + 29), 0, "too late to begin");
    let (mut runs, at) = (Runs::new(1), moment(30 * 100 + 1));
    runs.tick(&content, &BTreeMap::new(), &at);
    let key = content.events.iter().find(|event| runs.is_live(&event.key)).unwrap().key.clone();
    runs.close(&content, &key, &mut Out::default());
    runs.tick(&content, &BTreeMap::new(), &at);
    assert!(!runs.is_live(&key), "a host's stop holds for the rest of the slot");
}
