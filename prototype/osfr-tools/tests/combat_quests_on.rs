//! The combat quests switched on over the combat engine (piece `quests-dialog`).
//!
//! * Every fight file a quest stands on is played in the real engine: arrival, real attacks on
//!   whatever stands, every wave, the boss a rule wakes, the exit door at the last kill and
//!   the click on it. The kills the engine reports there are kept.
//! * Every enabled quest's fight steps are then counted in the production quest engine from
//!   exactly those kills: a `defeat` inside a fight only from a kind that fight reported, a
//!   `complete_dungeon` or `enter_fight` only for a fight that was played or a shipped battle.
//!
//! The giver, the turn-in and the reward of every enabled quest are the reachability gate's
//! (`tests/enabled_quest_reachability.rs`); the packets of a field kill, a fight kill and the
//! start screen are `tests/quest_combat_steps.rs` and `tests/shared_field_kill_quest_credit.rs`.
#[path = "support/fight_kit.rs"]
mod fight_kit;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;

use fight_kit::*;
use osfr_tools::{
    encounter::{
        EncounterEngine, EncounterPhase, FightFact, KillFact, Rank,
        brain::Act,
        director::{
            self, Life,
            fight::{Action, GoalKind, GoalState, Side},
        },
    },
    inventory::Inventory,
    profiles::ProfileState,
    quest_engine::{
        CharacterEligibility, QuestEngine, QuestEvent, QuestMessage, QuestProgress, QuestStatus,
    },
    rewards::RewardState,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::OnceLock,
};

const CHARACTER: u64 = 7;
/// The Frostfang battle has its own suite (`tests/fight_frostfang.rs`); it is still played here.
const MOST_SWINGS: usize = 60_000;

fn read(path: &std::path::Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The enabled fight files, in id order.
fn fight_files() -> Vec<Value> {
    let mut fights: Vec<Value> = fs::read_dir(content().join("fights"))
        .unwrap()
        .map(|entry| read(&entry.unwrap().path()))
        .filter(|fight| fight["enabled"] != false)
        .collect();
    fights.sort_by_key(|fight| fight["id"].as_u64());
    fights
}

/// Play one fight to its exit door and through it; the kinds its kills reported.
/// Actors that only a quest, a slow boss fight or a patient player brings out. This
/// player wins too fast for them, so they may still be asleep behind the open door.
const SLEEPERS: &[(u32, &[&str])] = &[
    (13076, &["source_"]), // Garros turns to his relics as he weakens.
    (13077, &["guard_"]),  // The cactus calls its thorn guards back underground.
    (14003, &["earth", "water", "fire", "air"]), // Oakheart's quest 3958563.
    (14008, &["hut_"]),
    (14012, &["han_toad", "hannah_toad"]), // The partner still stands when one is hurt.
    (14041, &["camp_crew_", "den_crew_"]),
    (14045, &["crew_"]),
    (14050, &["sleepy_trainer"]),          // Quest 3958551.
    (14057, &["bank_", "bend_", "creek_", "deep_", "far_nest_", "hill_", "near_nest_",
        "ridge_", "roots_", "royal_", "spur_"]), // Eggs hatch beside a player.
    (14072, &["bend2_egg", "crates1_egg", "crates3_egg", "far_bend3_egg", "loft2_egg",
        "loft3_egg", "remains_"]),
    (14122, &["w3.", "w4."]), // Geoffrey and the Queen stand from the start.
    (14127, &["gang_"]),      // So does Brock; his gangs come after 25 and 60 seconds.
    (14128, &["toy"]),
    (14134, &["pest_spawn_"]), // A pest splits only when it swells undisturbed.
    (14136, &["zombie_"]),     // Still inside the portal when it was destroyed.
];

fn play(base: &EncounterEngine, file: &Value) -> (u32, BTreeSet<u32>) {
    let id = file["id"].as_u64().unwrap() as u32;
    let mut engine = base.clone();
    let row = base
        .entrances()
        .unwrap()
        .entrances
        .iter()
        .find(|r| r.fight == Some(id));
    let credit = row.and_then(|r| r.counts_as).unwrap_or(id);
    let mut origin = home();
    engine.set_player_job(BRAWLER, 20);
    if let Some(row) = row {
        origin.position = row.at;
        engine.handle(&click(row.guid), 1, row.at, BRAWLER, 500).unwrap();
        assert_eq!(engine.take_pending_battle(row.at), Some(id), "{}", row.id);
    }
    engine.begin(id, origin.clone(), BRAWLER).unwrap();
    let ready = engine.on_zone_ready(BRAWLER, 1_000).unwrap();
    assert!(ready.facts.contains(&FightFact::Entered { fight: credit }), "fight {id}");
    // Contract: Colder Weather needs two Scouts. Neither entrance may pay that
    // objective from guards or grant both kills from a single clear.
    let mut contract = (credit == 14033).then(|| engine_at(3030031, &[10, 2, 1], 1));
    let mut burial = (id == 14007).then(|| engine_at(3957912, &[6, 1], 0));
    let mut vysha = (id == 14007).then(|| engine_at(3957622, &[20, 1], 0));
    if let Some(quest) = &mut vysha {
        assert!(!quest.on_event(kill(930075, None, BRAWLER as u32)).unwrap().changed);
        // Frog Log summons must not pay even when fought inside the correct cave.
        assert!(!quest.on_event(kill(930059, Some(id), BRAWLER as u32)).unwrap().changed);
    }
    let mut seen = spawned(&ready.replies);
    let first = engine.state().active.as_ref().unwrap().instance_id;
    let fight = engine
        .fight_run()
        .unwrap_or_else(|| panic!("fight {id}: the file's own run"))
        .definition()
        .clone();
    // This is a roster and credit check, not a balance simulation.
    engine.toggle_god();
    let arrive = fight.place.arrive;
    // With nothing standing the player walks the fight's named points, so a wave that waits
    // for a player there (a dungeon's finale) is called in.
    let points: Vec<[f32; 3]> = fight.points.values().flatten().copied().collect();
    let (mut now, mut kinds, mut kills) = (1_000, BTreeSet::new(), 0);
    for goal in &fight.objectives {
        // One with a route is walked below, once the way is clear.
        let (Some(to), None) = (&goal.to, &goal.route) else { continue };
        let home = fight.roster.iter().find(|s| &s.key == to).unwrap().spot;
        for i in fight.targets(&goal.target) {
            now += 100;
            engine.handle(&click(fight.guid(Some(i))), 1, fight.roster[i].spot, BRAWLER, now).unwrap();
        }
        for _ in 0..120 {
            now += 250;
            let walking = engine.tick(home, BRAWLER, now).unwrap();
            seen.extend(spawned(&walking.replies));
            if engine.fight_run().unwrap().goal(&goal.id).unwrap().0 == GoalState::Done {
                break;
            }
        }
        assert_eq!(engine.fight_run().unwrap().goal(&goal.id).unwrap().0, GoalState::Done);
    }
    // Bone Bog's three flocks are independent proximity triggers. Follow the climb
    // before targeting the Banshee, who is already visible on arrival. Stay near
    // each caster and clear its bats so the next capped summon can actually fire.
    let cemetery = [
        ("ridge", "west_caster", "west_bats", "flock"),
        ("east_turn", "east_caster", "east_bats", "east_flock"),
        ("crest", "ascent_3", "crest_bats", "crest_flock"),
    ];
    if id == 13072 {
        for (point, caster, tag, _) in cemetery {
            now += 700;
            let arrival = engine.tick(fight.points[point][0], BRAWLER, now).unwrap();
            seen.extend(spawned(&arrival.replies));
            let home = fight.roster.iter().find(|s| s.key == caster).unwrap().spot;
            for (i, bat) in fight.roster.iter().enumerate() {
                if !bat.tags.iter().any(|t| t == tag) {
                    continue;
                }
                let guid = fight.guid(Some(i));
                let deadline = now + 30_000;
                while engine.fight_run().unwrap().life(guid) != Some(Life::Dead) {
                    now += 700;
                    assert!(now <= deadline, "{} did not spawn and die near {caster}", bat.key);
                    let tick = engine.tick(home, BRAWLER, now).unwrap();
                    seen.extend(spawned(&tick.replies));
                    assert!(tick.kills.is_empty());
                    if let Some((_, at, false)) = engine.standing_enemies().into_iter().find(|e| e.0 == guid) {
                        let hit = engine.attack(guid, at, BRAWLER, 0, now + 100).unwrap();
                        seen.extend(spawned(&hit.replies));
                        for kill in hit.kills {
                            assert_eq!(kill.fight, Some(credit));
                            kinds.insert(kill.kind);
                            kills += 1;
                        }
                    }
                }
            }
        }
    }
    // The Trove's rooms are separate islands: the opening talk moves the player to the first.
    if id == 14041 {
        for _ in 0..80 {
            now += 200;
            seen.extend(spawned(&engine.tick(fight.points["intro"][0], BRAWLER, now).unwrap().replies));
        }
    }
    // Treeleaf's Arboreants call their seedlings while they fight: let each finish calling.
    if id == 14067 {
        for tree in fight.roster.iter().filter(|s| s.key.starts_with("arboreant_")) {
            for _ in 0..44 {
                now += 250;
                seen.extend(spawned(&engine.tick(tree.spot, BRAWLER, now).unwrap().replies));
            }
        }
    }
    let mut wait_for_illusions = id == 13016;
    let last = (id == 13072 || wait_for_illusions).then(|| {
        fight.guid(Some(fight.roster.iter().position(|s| s.boss).unwrap()))
    });
    // An escort walks her route only with the player near: stay with her once all is quiet.
    let mut escort = fight.objectives.iter()
        .find(|g| g.kind == GoalKind::Escort && g.route.is_some())
        .and_then(|g| fight.roster.iter().position(|s| Some(&s.key) == g.target.actor.as_ref()))
        .map(|i| (fight.guid(Some(i)), fight.roster[i].spot));
    for step in 0..MOST_SWINGS {
        let run = engine.fight_run().unwrap();
        let captive = run.freeable().into_iter().next();
        let enemies = engine.standing_enemies();
        // Timed bonus targets can still appear after the primary objective (Nature's Essence).
        if run.exit_is_open() && enemies.is_empty()
            // The Wraiths open the exit before the optional quest confrontation.
            && (id != 14105 || kinds.contains(&1410502))
            && fight.objectives.iter().all(|g| run.goal(&g.id).unwrap().0 == GoalState::Done)
        {
            break;
        }
        now += 700;
        let mut at_tick = arrive;
        if let Some((guid, at)) = captive {
            let freed = engine.handle(&click(guid), 1, at, BRAWLER, now).unwrap();
            if let Some(quest) = &burial {
                assert!(!freed.facts.iter().any(|f| matches!(f, FightFact::Freed { .. })));
                let bonus = engine.fight_run().unwrap().goal("bonus").unwrap();
                assert_eq!((bonus.1, bonus.2), (quest.progress(3957912).unwrap().counts[0], 6));
            }
            seen.extend(spawned(&freed.replies));
            at_tick = at;
        } else if let Some((guid, at, _)) = enemies.iter().copied().find(|(guid, _, shield)| {
            !shield && (Some(*guid) != last || enemies.len() == 1)
        }) {
            let hit = engine.attack(guid, at, BRAWLER, 0, now).unwrap();
            seen.extend(spawned(&hit.replies));
            at_tick = at;
            // Sy-W_AHbwcw 376–412 s: keep Liana alive after engaging her. A fast
            // kill skips the guardians; the full roster replay needs both illusions.
            if wait_for_illusions && Some(guid) == last {
                wait_for_illusions = false;
                assert!(hit.kills.is_empty());
                let deadline = now + 30_000;
                while engine.fight_run().unwrap().alive("illusions") == 0 {
                    now += 100;
                    assert!(now <= deadline, "fight {id}: Liana never summoned her illusions");
                    let tick = engine.tick(at, BRAWLER, now).unwrap();
                    seen.extend(spawned(&tick.replies));
                    assert!(tick.kills.is_empty());
                }
                assert_eq!(engine.fight_run().unwrap().alive("actor:boss"), 0);
            }
            for kill in &hit.kills {
                assert_eq!(kill.fight, Some(credit), "fight {id}: a kill names its credit");
                kinds.insert(kill.kind);
                if let Some(quest) = &mut burial {
                    let before = quest.progress(3957912).unwrap().counts[0];
                    quest.on_event(QuestEvent::Kill { fact: kill.clone() }).unwrap();
                    let count = quest.progress(3957912).unwrap().counts[0];
                    assert_eq!(count, before + u32::from(kill.kind == 1400702));
                    let bonus = engine.fight_run().unwrap().goal("bonus").unwrap();
                    assert_eq!((bonus.1, bonus.2), (count, 6));
                    assert_eq!(bonus.0 == GoalState::Done, count == 6);
                }
                if let Some(quest) = &mut vysha {
                    let before = quest.progress(3957622).unwrap().counts[0];
                    quest.on_event(QuestEvent::Kill { fact: kill.clone() }).unwrap();
                    let cray = matches!(kill.kind, 1400706 | 930075 | 930078 | 950016);
                    assert_eq!(quest.progress(3957622).unwrap().counts[0], (before + u32::from(cray)).min(20));
                }
                if let Some(quest) = &mut contract {
                    let changed = quest.on_event(QuestEvent::Kill { fact: kill.clone() }).unwrap().changed;
                    assert_eq!(changed, engine.fight_run().unwrap().exit_is_open(), "fight {id}: only the final Scout counts");
                }
            }
            kills += hit.kills.len();
        } else if let Some((_, at)) = escort {
            // One tick moves her a short step at most: tick as often as the gateway does.
            now -= 600;
            at_tick = at;
        } else if !points.is_empty() {
            at_tick = points[step % points.len()];
        }
        let tick = engine.tick(at_tick, BRAWLER, now + 100).unwrap();
        if let Some((guid, at)) = &mut escort {
            for p in tick.replies.iter().filter(|p| p.starts_with(&[125, 0]) && p[2..10] == guid.to_le_bytes()) {
                *at = std::array::from_fn(|i| f32::from_le_bytes(p[10 + i * 4..14 + i * 4].try_into().unwrap()));
            }
        }
        seen.extend(spawned(&tick.replies));
        assert!(tick.kills.is_empty(), "fight {id}: only attacks kill here");
        assert_eq!(
            engine.run_phase(),
            Some(EncounterPhase::Fighting),
            "fight {id}: nothing ends it before the door"
        );
    }
    let run = engine.fight_run().unwrap();
    assert!(
        run.exit_is_open(),
        "fight {id}: the exit door never opened ({kills} kills, {} standing)",
        engine.standing_enemies().len()
    );
    // Allies (a dungeon's captives and the NPC it is fought for) are not fought, nor a
    // spawner's brood (tag `brood` or `<spawner>_brood`) still inside it when it was destroyed (the Bixie Tunnels).
    let mut waves = BTreeMap::new();
    let mut bosses = Vec::new();
    let mut enemies = 0;
    for (i, slot) in fight.roster.iter().enumerate() {
        if slot.side != Side::Enemy {
            continue;
        }
        let guid = fight.guid(Some(i));
        let life = run.life(guid).unwrap();
        let sleeps = SLEEPERS.iter().any(|(fight, keys)| {
            *fight == id && keys.iter().any(|key| slot.key.starts_with(key))
        });
        if life == Life::Waiting && (sleeps || slot.tags.iter().any(|t| t.ends_with("brood"))) {
            continue;
        }
        let spawn = seen.iter().position(|&g| g == guid)
            .unwrap_or_else(|| panic!("fight {id}: {} never appeared", slot.key));
        let scripted_leave = fight.script.iter().flat_map(|rule| &rule.steps).any(|step| {
            matches!(step.action, Action::Brain(Act::Leave(_)))
                && step.on.as_ref().is_some_and(|tag| slot.tags.contains(tag))
        });
        // One that a rule would send away can also fall first (the Queen's Enslaved Guardians).
        if !(scripted_leave && life == Life::Gone) {
            assert_eq!(life, Life::Dead, "fight {id}: {}", slot.key);
            enemies += 1;
        }
        if let Some((wave, _)) = slot.wave {
            let (first_spawn, count) = waves.entry(wave).or_insert((spawn, 0));
            *first_spawn = (*first_spawn).min(spawn);
            *count += 1;
        }
        if slot.boss {
            bosses.push((&slot.key, life));
        }
    }
    if let Some(quest) = contract {
        assert_eq!(quest.progress(3030031).unwrap().counts[1], 1, "fight {id}");
        assert_eq!(bosses.len(), 1, "fight {id}: guards must not show boss bars");
    }
    if let Some(quest) = vysha {
        assert_eq!(quest.progress(3957622).unwrap().counts, [20, 0]);
    }
    if let Some(mut quest) = burial {
        assert_eq!(quest.progress(3957912).unwrap().counts, [6, 0]);
        quest.on_event(QuestEvent::TalkToNpc { npc_id: 9500000076 }).unwrap();
        assert_eq!(quest.state().pending_turnin, Some(3957912));
        let inventory = Inventory::load(npc_quest_chain::reference_with_reward_items(), None).unwrap();
        let coins = inventory.state().coins;
        let profiles = ProfileState {
            version: 1,
            active: BRAWLER,
            unlocked: BTreeSet::from([BRAWLER]),
            experience: BTreeMap::new(),
        };
        let bag = RewardState::new(inventory, profiles, 1000);
        let (_, paid) = quest.finish_turnin(3957912, &bag).unwrap();
        assert_eq!(quest.progress(3957912).unwrap().status, QuestStatus::Completed);
        assert_eq!(paid.inventory.state().coins, coins + 24);
        assert!(!quest.finish_turnin(3957912, &paid).unwrap().0.changed);
    }
    // Proximity waves are stored by ID. Check and report them in route order.
    let wave_order: Vec<_> = if id == 13072 {
        assert_eq!(waves.len(), cemetery.len());
        cemetery
            .iter()
            .map(|&(_, _, _, name)| {
                let w = fight.waves.iter().position(|wave| wave.id == name).unwrap();
                waves[&w]
            })
            .collect()
    } else {
        waves.values().copied().collect()
    };
    assert!(wave_order.iter().map(|w| w.0).is_sorted(), "fight {id}: wave starts {waves:?}");
    for goal in &fight.objectives {
        assert_eq!(run.goal(&goal.id).unwrap().0, GoalState::Done, "fight {id}: {}", goal.id);
    }
    assert_eq!(
        run.kills as usize, enemies,
        "fight {id}: every enemy of the roster was fought"
    );
    // A kind with no kill-credit id reports no kill (the captured battle's Prowlers); the
    // quest fights give every kind one.
    assert!(
        kills == enemies || id == 12365,
        "fight {id}: {kills} kills reported for {enemies} enemies"
    );
    let exit = fight.exit_spot();
    let won = engine
        .handle(
            &click(fight.guid(None)),
            1,
            [exit[0], exit[1], exit[2] - 2.0],
            BRAWLER,
            now + 5_000,
        )
        .unwrap();
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Won), "fight {id}");
    assert!(won.facts.contains(&FightFact::Won { fight: credit }), "fight {id}");
    assert_eq!(won.win_completed, Some(credit), "fight {id}");
    assert_eq!(won.rewards.len(), 1, "fight {id}");
    if id == 14016 {
        assert!(matches!(won.rewards[0].items.last(), Some((75871..=75882, 1))));
    }
    if id == 14007 {
        assert!(matches!(won.rewards[0].items.last(), Some((75853..=75858, 1))));
    }
    // The file's coins, and the wheel's coin slot when the wheel stops on it (rc-0137).
    let coins = file["rewards"]["coins"].as_u64().unwrap_or(0);
    let slot = file["rewards"]["wheel_coins"].as_u64().unwrap_or(0);
    let bonus = file["rewards"]["bonus"]["coins"].as_u64().unwrap_or(0);
    let paid = u64::from(won.rewards[0].coins);
    assert!(
        [0, slot, bonus, slot + bonus].contains(&paid.wrapping_sub(coins)),
        "fight {id}: the file's coins are paid"
    );
    let returned = engine.exit().unwrap();
    assert_eq!(returned.zoning.unwrap().position, origin.position, "fight {id}");
    // Repeatable fights must not persist a spent reward flag or a live instance.
    let saved = serde_json::to_vec(engine.state()).unwrap();
    let restored: osfr_tools::encounter::EncounterState = serde_json::from_slice(&saved).unwrap();
    assert!(restored.active.is_none() && !restored.rewarded.contains(&id), "fight {id}");
    assert_ne!(restored.next_instance_id, first, "fight {id}");
    let duplicate = engine.exit().unwrap();
    assert!(duplicate.zoning.is_none() && duplicate.rewards.is_empty(), "fight {id}");
    if let Some(row) = row {
        engine.handle(&click(row.guid), 1, row.at, BRAWLER, now + 6_000).unwrap();
        assert_eq!(engine.take_pending_battle(row.at), Some(id), "{}", row.id);
    }
    engine.begin(id, origin, BRAWLER).unwrap();
    engine.on_zone_ready(BRAWLER, now + 7_000).unwrap();
    assert_ne!(engine.state().active.as_ref().unwrap().instance_id, first, "fight {id}");
    let replay = engine.fight_run().unwrap();
    assert_eq!(replay.kills, 0, "fight {id}");
    if matches!(id, 14007 | 14016) {
        assert_eq!(replay.goal("bonus").unwrap().1, 0);
    }
    assert!(!replay.exit_is_open(), "fight {id}");
    let sizes: Vec<_> = wave_order.into_iter().map(|(_, n)| n).collect();
    eprintln!("cleared: {id} credit={credit} waves={sizes:?} bosses={bosses:?} deaths={enemies} coins={paid}");
    (credit, kinds)
}

/// Fight id to the kinds its kills report: every fight file played, plus the rosters of the
/// `field_battles.json` rows (their runs are `tests/field_battle_roster.rs`).
fn fights_played() -> &'static BTreeMap<u32, BTreeSet<u32>> {
    static PLAYED: OnceLock<BTreeMap<u32, BTreeSet<u32>>> = OnceLock::new();
    PLAYED.get_or_init(|| {
        let mut base = EncounterEngine::load(content(), None).unwrap();
        base.load_field_battles(&content().join("field_battles.json")).unwrap();
        base.prepare_fights().unwrap();
        let mut played: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for file in fight_files() {
            let id = file["id"].as_u64().unwrap() as u32;
            // Only a Medic's Shock Paddles end this lesson (medic_shock_paddles.rs).
            if id == 14098 {
                let kinds = file["kinds"].as_object().unwrap().values();
                let kinds = kinds.map(|kind| kind["definition_id"].as_u64().unwrap() as u32);
                played.entry(id).or_default().extend(kinds);
                continue;
            }
            let (credit, mut kinds) = play(&base, &file);
            // Only an open quest calls the trainer and Oakheart's four elementals.
            match id {
                14050 => kinds.extend([1405098]),
                14003 => kinds.extend(1400305..=1400308),
                _ => {}
            }
            if credit != id {
                played.entry(credit).or_default().extend(&kinds);
            }
            played.entry(id).or_default().extend(kinds);
        }
        let battles = read(&content().join("field_battles.json"));
        for battle in battles["battles"].as_array().unwrap() {
            let kinds = battle["enemies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|enemy| enemy["definition_id"].as_u64().unwrap() as u32);
            played
                .entry(battle["id"].as_u64().unwrap() as u32)
                .or_default()
                .extend(kinds);
        }
        played
    })
}

#[test]
fn every_quest_fight_plays_from_arrival_through_the_exit_door() {
    let played = fights_played();
    let files = fight_files();
    assert!(files.len() >= 40, "the quest fights ship: {}", files.len());
    for file in &files {
        let id = file["id"].as_u64().unwrap() as u32;
        assert!(!played[&id].is_empty(), "fight {id} reported no kill");
    }
    // The loader the engine uses takes the whole folder at once (ids, limits, the catalogue).
    let loaded = director::load_dir(&content()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(loaded.iter().filter(|f| f.is_enabled()).count(), files.len());
}

fn eligibility() -> CharacterEligibility {
    CharacterEligibility {
        player_level: 20,
        nonmember_quest_limit: 30,
        member_quest_limit: 30,
        ..Default::default()
    }
}

/// The shipped catalogue with `quest` active and every step before `step` done.
fn engine_at(quest: u32, required: &[u32], step: usize) -> QuestEngine {
    let engine =
        QuestEngine::from_split_content(&content(), CHARACTER, eligibility(), None).unwrap();
    let mut state = engine.state().clone();
    let counts = required
        .iter()
        .enumerate()
        .map(|(index, required)| if index < step { *required } else { 0 })
        .collect();
    state.quests.insert(
        quest,
        QuestProgress {
            status: QuestStatus::Active,
            counts,
        },
    );
    QuestEngine::from_split_content(&content(), CHARACTER, eligibility(), Some(state)).unwrap()
}

fn kill(kind: u32, fight: Option<u32>, job: u32) -> QuestEvent {
    QuestEvent::Kill {
        fact: KillFact {
            kind,
            guid: 1,
            rank: Rank::Normal,
            tags: Vec::new(),
            zone: 0,
            area: None,
            fight,
            solo: true,
            job,
            ability: None,
            item: None,
        },
    }
}

#[test]
fn chaggis_counts_only_nibblers_in_the_battle() {
    let mut quest = engine_at(3957451, &[9, 1], 0);
    for (enemy, fight) in [(930015, None), (930015, Some(14070)), (950169, Some(14066))] {
        assert!(!quest.on_event(kill(enemy, fight, BRAWLER as u32)).unwrap().changed);
    }
    quest.on_event(kill(930015, Some(14066), BRAWLER as u32)).unwrap();
    assert_eq!(quest.state().quests[&3957451].counts, [1, 0]);
}

#[test]
fn warm_fuzzy_feeling_excludes_ordinary_bears_and_other_instances() {
    let mut quest = engine_at(3958139, &[20, 1], 0);
    for (kind, fight) in [(930051, None), (930051, Some(14042)), (1404201, Some(14016)), (950101, Some(14042))] {
        assert!(!quest.on_event(kill(kind, fight, BRAWLER as u32)).unwrap().changed);
    }
    quest.on_event(kill(1404201, Some(14042), BRAWLER as u32)).unwrap();
    assert_eq!(quest.progress(3958139).unwrap().counts, [1, 0]);
}

#[test]
fn safety_first_counts_both_species_before_whigguma_in_either_order() {
    const QUEST: u32 = 3957514;
    let talk = || QuestEvent::TalkToNpc { npc_id: 9500000231 };
    let open = |q: &QuestEngine| q.current_objectives(QUEST).iter().map(|o| o.id).collect::<Vec<_>>();
    let moldy = (950169, 6, 1);
    let rotten = (1407001, 3, 2);
    for (first, second) in [(rotten, moldy), (moldy, rotten)] {
        let mut q = engine_at(QUEST, &[6, 3, 1], 0);
        assert_eq!(open(&q), [1, 2]);
        for (kind, fight) in [(2813, Some(14070)), (first.0, None), (second.0, Some(14066))] {
            assert!(!q.on_event(kill(kind, fight, 43)).unwrap().changed);
        }
        let hit = |kind| kill(kind, Some(14070), 43);
        for _ in 0..first.1 {
            assert!(!q.on_event(hit(first.0)).unwrap().activated_step());
        }
        assert_eq!(open(&q), [second.2]);
        assert!(!q.on_event(hit(first.0)).unwrap().changed);
        assert!(!q.on_event(talk()).unwrap().changed);
        q = QuestEngine::from_split_content(&content(), CHARACTER, eligibility(), Some(q.state().clone())).unwrap();
        let packets = q.active_login_packets(&BTreeSet::new()).unwrap();
        for (id, required) in [(1, 6), (2, 3), (3, 1)] {
            let activation = QuestMessage::ObjectiveActivated { quest_id: QUEST, objective_id: id, required };
            assert_eq!(packets.contains(&activation.encode_exact().unwrap()), id == second.2);
        }
        for n in 1..=second.1 {
            assert_eq!(q.on_event(hit(second.0)).unwrap().activated_step(), n == second.1);
        }
        assert_eq!(q.progress(QUEST).unwrap().counts, [6, 3, 0]);
        assert_eq!(open(&q), [3]);
        assert!(q.on_event(talk()).unwrap().changed);
        assert_eq!(q.state().pending_turnin, Some(QUEST));
    }
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// Every enabled quest: each `defeat` that names kinds or a fight, each `complete_dungeon` and
/// each `enter_fight` counts from what a played fight (or the open world) reports.
#[test]
fn every_enabled_fight_step_counts_from_the_kills_the_fights_report() {
    let played = fights_played();
    let (mut steps, mut in_fights) = (0, BTreeSet::new());
    for entry in fs::read_dir(content().join("quests")).unwrap() {
        let document = read(&entry.unwrap().path());
        for record in document["records"].as_array().unwrap() {
            if record["enabled"] == false {
                continue;
            }
            let quest = number(&record["id"]).unwrap();
            let goals = record["objectives"].as_array().unwrap();
            let required: Vec<u32> = goals
                .iter()
                .map(|goal| number(&goal["count"]).or(number(&goal["quantity"])).unwrap_or(1))
                .collect();
            for (step, goal) in goals.iter().enumerate() {
                let fight = number(&goal["in_fight"]);
                let event = match goal["kind"].as_str().unwrap_or_default() {
                    "defeat" => {
                        // A step with an area, zone, ability or item rule is its own suite's.
                        if ["in_area", "in_zone", "ability", "item"]
                            .iter()
                            .any(|key| !goal[*key].is_null() || !goal["with"][*key].is_null())
                        {
                            continue;
                        }
                        let kinds: Vec<u32> = number(&goal["model_id"])
                            .into_iter()
                            .chain(goal["kinds"].as_array().into_iter().flatten().filter_map(number))
                            .collect();
                        let kind = match (fight, kinds.first()) {
                            // Inside a fight: a kind that fight really reported.
                            (Some(id), _) => {
                                let reported = played.get(&id).unwrap_or_else(|| {
                                    panic!("quest {quest}: fight {id} is not a played fight")
                                });
                                in_fights.insert(id);
                                *reported
                                    .iter()
                                    .find(|kind| kinds.is_empty() || kinds.contains(kind))
                                    .unwrap_or_else(|| {
                                        panic!("quest {quest}: fight {id} reports none of {kinds:?}")
                                    })
                            }
                            (None, Some(kind)) => *kind,
                            (None, None) => continue,
                        };
                        let job = number(&goal["with"]["job"]).unwrap_or(43);
                        if fight.is_some() {
                            let mut engine = engine_at(quest, &required, step);
                            let outside = engine.on_event(kill(kind, None, job)).unwrap();
                            assert!(
                                !outside.changed,
                                "quest {quest} step {step}: a kill outside fight {fight:?} counts nothing"
                            );
                        }
                        kill(kind, fight, job)
                    }
                    "complete_dungeon" => {
                        let id = number(&goal["encounter_id"]).unwrap();
                        assert!(
                            played.contains_key(&id) || id == 411,
                            "quest {quest}: fight {id} is not a played fight"
                        );
                        QuestEvent::CompleteDungeon { encounter_id: id }
                    }
                    "enter_fight" => {
                        let id = number(&goal["fight_id"]).unwrap();
                        assert!(
                            played.contains_key(&id),
                            "quest {quest}: fight {id} is not a played fight"
                        );
                        QuestEvent::EnterFight { fight_id: id }
                    }
                    _ => continue,
                };
                let mut engine = engine_at(quest, &required, step);
                assert!(
                    engine.on_event(event).unwrap().changed,
                    "quest {quest} step {step}: the fight's own fact counts"
                );
                assert_eq!(engine.progress(quest).unwrap().counts[step], 1);
                steps += 1;
            }
        }
    }
    assert!(steps >= 35, "fight steps counted: {steps}");
    assert!(!in_fights.is_empty(), "some step names its fight");
}
