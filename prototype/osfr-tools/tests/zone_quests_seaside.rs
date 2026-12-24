//! T466: the Seaside Tour (`3000320`-`3000323`) and Feminine Touch (`3000360`),
//! community zone quests imported as data only into
//! `data/content/quests/zone_seaside.json` at existing Seaside `legacy_data` rows.
//!
//! Every test drives the production paths in `tests/support/npc_quest_chain.rs`:
//! 26/8 -> 26/10 -> 26/6 offers (49/1, decoded with the production reader), 49/2
//! accepts, `Gameplay::on_location` for the visit goals, Talk steps, the 26/6 that
//! releases the held 49/13, and the 49/14 turn-in.
//!
//! Client readers (IDA, 2014 client; no new wire): 26/3 payload reader `0x00a9ef10`
//! stores the first dword after the 4-byte header as the dialogue body, which a
//! completed talk step fills with its `dialogue_string_id`; 49/13
//! `QuestEndPacket::ReadFields` `0x00c7b990` reads the actor at `6..14`, quest
//! `14..18`, end text `18..22`, one dword, then the reward bundle `0x008e7930`.

#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;

use npc_quest_chain::{
    CHARACTER, Fixture, accept, active_job, assert_no_offer, assert_packet_changes_nothing,
    character_at_for, coins, content_position, counts, dialogue_choice, end_screen_reward,
    finish_quest, has_family, interact, menu_option, npc_select, objective_complete, offer,
    pending_turnin, profile_xp, quest_end_reply, quest_reply, quest_status, release_end_screen,
    saved, seed_active_profile, send, talk,
};
use osfr_tools::{
    character_store::CharacterState,
    gameplay::{Gameplay, Outcome},
    npc_interaction::{decode_dialogue_26_3, decode_quest_offer_49_1},
    quest_engine::QuestStatus,
};

const SPRITZY: u64 = 9_500_000_629;
const COLE: u64 = 9_500_000_567;
const SEASPRAY: u64 = 9_500_000_623;
const DIGGY: u64 = 9_000_000_070;
const BRENNA: u64 = 9_500_000_562;
const YANCY: u64 = 9_500_000_645;
const TAZINNA: u64 = 9_500_000_633;
const EMUZZ: u64 = 9_500_000_580;
const OTHER: u64 = CHARACTER + 1;
const ADVENTURER: i32 = 1;
const MINER: i32 = 14;
/// The fork's RewardCoins on every quest here (R).
const COINS: u32 = 30;

/// The fork's hand-placed visit points (R), as authored in `zone_seaside.json`.
const GAZEBO: [f32; 3] = [-690.38, 2.3, -1060.25];
const KOODINI: [f32; 3] = [-379.92, -6.58, -1168.87];
const BOARDWALK: [f32; 3] = [-426.24, -18.72, -1223.69];

enum Step {
    Visit([f32; 3]),
    /// A talk goal and the 26/3 body its NPC speaks when the step completes (0: none).
    Talk(u64, u32),
    /// T543: a talk step that completes only after its conversation ends.
    Conversation(u64, u32),
}

struct Quest {
    id: u32,
    giver: u64,
    /// Title, intro and description ids the 49/1 card carries.
    card: [u32; 3],
    /// Every goal before the final Talk at `turnin`.
    steps: &'static [Step],
    turnin: u64,
    end_text: u32,
    xp: u32,
}

const WELCOME: Quest = Quest {
    id: 3_000_320,
    giver: SPRITZY,
    card: [93_283, 93_282, 93_284],
    steps: &[Step::Visit(GAZEBO), Step::Talk(SPRITZY, 93_316)],
    turnin: COLE,
    end_text: 93_335,
    xp: 20,
};
const OLDEST: Quest = Quest {
    id: 3_000_321,
    giver: COLE,
    card: [93_399, 93_398, 140_222],
    steps: &[Step::Talk(SEASPRAY, 93_409)],
    turnin: COLE,
    end_text: 93_401,
    xp: 20,
};
const TOURING: Quest = Quest {
    id: 3_000_322,
    giver: COLE,
    card: [93_420, 93_419, 93_421],
    steps: &[
        Step::Visit(KOODINI),
        Step::Visit(BOARDWALK),
        // No step line and no greeting: Diggy's own first line, never an empty box.
        Step::Talk(DIGGY, 6_301_081),
    ],
    turnin: COLE,
    end_text: 93_422,
    xp: 30,
};
const TESTING: Quest = Quest {
    id: 3_000_323,
    giver: COLE,
    card: [93_447, 93_449, 93_454],
    steps: &[Step::Conversation(BRENNA, 93_464)],
    turnin: COLE,
    end_text: 93_451,
    xp: 30,
};
const FEMININE: Quest = Quest {
    id: 3_000_360,
    giver: YANCY,
    card: [101_400, 101_408, 101_410],
    steps: &[Step::Talk(TAZINNA, 101_412), Step::Talk(EMUZZ, 101_414)],
    turnin: YANCY,
    end_text: 101_411,
    xp: 20,
};
const TOUR: [&Quest; 4] = [&WELCOME, &OLDEST, &TOURING, &TESTING];

fn at(guid: u64, npc: u64) -> CharacterState {
    character_at_for(guid, 0, content_position("seaside.json", npc))
}

fn standing(guid: u64, position: [f32; 3]) -> CharacterState {
    character_at_for(guid, 0, position)
}

fn player(fixture: &Fixture, guid: u64, active: i32) -> Gameplay {
    let mut state = fixture.game_as(guid, None).state();
    seed_active_profile(&mut state, active, &[ADVENTURER]);
    fixture.game_as(guid, Some(state))
}

const BANANI: u64 = 9_500_000_554;
const BRAIN_FREEZE: u32 = 3_954_019;

fn brain_freeze_card(game: &mut Gameplay, start: &CharacterState, now: u64) -> Vec<u8> {
    let menu = interact(game, start, BANANI, now);
    let choose = npc_select(BANANI, menu_option(&menu, 47_230));
    let offered = send(game, start, &choose, now + 10);
    let card = offered.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).unwrap();
    let mut go = vec![39, 0, 5];
    go.extend(&card[3..7]);
    go.extend([255; 8]);
    go
}

fn seaside_coin(game: &mut Gameplay, guid: u64, entry: i32, flag: u8, now: u64) {
    use npc_quest_chain::{npc_interact, removed};
    let position = game.npc_table().unwrap().actor_position(guid).unwrap();
    let here = standing(CHARACTER, position);
    game.update_npc_visibility(&here).unwrap();
    let mut packet = npc_interact(guid);
    packet[12] = flag;
    let collected = send(game, &here, &packet, now);
    assert!(collected.replies.iter().any(|p| {
        p.starts_with(&[38, 0, 10, 0]) && p.get(4..8) == Some(entry.to_le_bytes().as_slice())
    }), "entry {entry} missing");
    let diff = Outcome { replies: game.update_npc_visibility(&here).unwrap(), ..Default::default() };
    assert!(removed(&diff, guid));
    packet[12] ^= 1;
    let replay = send(game, &here, &packet, now + 1);
    assert!(!replay.changed && replay.replies.is_empty());
}

#[test]
fn brain_freeze_quit_and_timeout_leave_coins_usable_and_old_quits_do_not_end_replay() {
    use npc_quest_chain::said;
    let fixture = Fixture::new().with_bulk_quests();
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let start = at(CHARACTER, BANANI);
    offer(&mut game, &start, BANANI, BRAIN_FREEZE, 1_000);
    accept(&mut game, &start, BRAIN_FREEZE, 1_010);
    let before = (coins(&game), profile_xp(&game, ADVENTURER));
    let mut first = brain_freeze_card(&mut game, &start, 2_000);
    let coin = 100_000_001_946;
    let pos = game.npc_table().unwrap().actor_position(coin).unwrap();
    let here = standing(CHARACTER, pos);
    let denied = interact(&mut game, &here, coin, 2_050);
    assert!(said(&denied, "Finish what you are doing first."));
    send(&mut game, &start, &first, 2_100);
    let high = standing(CHARACTER, [pos[0], pos[1] + 20.0, pos[2]]);
    assert!(said(&interact(&mut game, &high, coin, 3_000), "Move closer"));
    seaside_coin(&mut game, coin, 1937, 1, 4_000);
    first[2] = 6;
    let lost = |out: &Outcome| out.replies.iter().any(|p| {
        p.starts_with(&[39, 0, 18]) && p[15] == 0
    });
    assert!(lost(&send(&mut game, &here, &first, 5_000)));
    send(&mut game, &here, &[26, 0, 42, 0], 5_010);
    seaside_coin(&mut game, 100_000_002_097, 1958, 0, 6_000);

    let mut second = brain_freeze_card(&mut game, &start, 7_000);
    assert_ne!(first[3..7], second[3..7]);
    send(&mut game, &start, &second, 7_100);
    second[2] = 6;
    second[7] = 0;
    for stale in [&first[..], &second[..7], &second[..]] {
        let reply = send(&mut game, &start, stale, 8_000);
        assert!(!reply.changed && reply.replies.is_empty());
    }
    assert!(!game.pet_tick(&start, 187_099).as_ref().is_some_and(lost));
    assert!(game.pet_tick(&start, 187_100).as_ref().is_some_and(lost));
    send(&mut game, &start, &[26, 0, 42, 0], 187_110);
    seaside_coin(&mut game, 100_000_002_098, 1959, 1, 188_000);
    game = fixture.reload_serialized(&game);
    assert_eq!(counts(&game, BRAIN_FREEZE), [0, 0]);
    assert_eq!((coins(&game), profile_xp(&game, ADVENTURER)), before);
    let ledger = game.state().progression_extras.unwrap().collections;
    assert!([1937, 1958, 1959].into_iter().all(|entry| ledger.is_collected(entry)));
}

/// DY-YAUQlO3g: all six goals open at Go, but Cherri is reached first and Meloni last.
#[test]
fn brain_freeze_visits_six_beachgoers_then_returns_to_banani() {
    const QUEST: u32 = BRAIN_FREEZE;
    let fixture = Fixture::new().with_bulk_quests();
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let start = at(CHARACTER, BANANI);
    offer(&mut game, &start, BANANI, QUEST, 1_000);
    accept(&mut game, &start, QUEST, 1_010);
    let before = coins(&game);
    let go = brain_freeze_card(&mut game, &start, 2_000);
    let started = send(&mut game, &start, &go, 2_100);
    let names: Vec<_> = started.replies.iter().filter(|p| p.starts_with(&[47, 0, 1]))
        .map(|p| u32::from_le_bytes(p[11..15].try_into().unwrap())).collect();
    assert_eq!(names, [101195, 101197, 101199, 101201, 101203, 101205]);
    let route = [
        (14, 100_000_001_859_u64, 5_u32), // Cherri
        (16, 100_000_001_857, 4), // Lelime
        (22, 100_000_001_884, 3), // Peach
        (28, 100_000_001_850, 2), // Beebee
        (54, 100_000_001_902, 6), // Coli
        (62, 9_500_000_600, 7), // Meloni
    ];
    for (seconds, actor, goal) in route {
        let beach = if actor == 9_500_000_600 {
            at(CHARACTER, actor)
        } else {
            standing(CHARACTER, game.npc_table().unwrap().actor_position(actor).unwrap())
        };
        assert_eq!(counts(&game, QUEST), [0, 0]);
        assert_eq!(coins(&game), before);
        let step = game.pet_tick(&beach, 2_100 + seconds * 1000).unwrap();
        let mut check = vec![47, 0, 3];
        check.extend(goal.to_le_bytes());
        assert!(step.replies.contains(&check), "goal {goal} at {seconds}s");
        let verdict = step.replies.iter().find(|p| p.starts_with(&[39, 0, 18]));
        assert_eq!(verdict.map(|p| p[15]), (seconds == 62).then_some(1));
    }
    assert_eq!(counts(&game, QUEST), [1, 0]);
    assert_eq!(coins(&game), before + 45);
    seaside_coin(&mut game, 100_000_001_946, 1937, 0, 65_000);
    game = fixture.game(Some(serde_json::from_slice(&saved(&game)).unwrap()));
    assert_eq!(counts(&game, QUEST), [1, 0]);
    talk(&mut game, &start, BANANI, 70_000);
    assert_eq!(pending_turnin(&game), Some(QUEST));
    let end = release_end_screen(&mut game, &start, QUEST, BANANI, 47_232, 70_010);
    assert_eq!(end_screen_reward(&end), (15, 0));
    finish_quest(&mut game, &start, QUEST, ADVENTURER, 15, 0, 70_020);
    send(&mut game, &start, &quest_end_reply(QUEST), 70_030);
    assert_eq!(coins(&game), before + 60, "the quest and game each pay once");
}

#[test]
fn rainchaser_unlocks_each_bucket_and_only_pays_for_matching_returns() {
    use npc_quest_chain::{TALK_LABEL, find_menu_option, npc_interact, pick, pickups};
    use osfr_tools::startup_world::parse_add_npc;
    const RAIN: u64 = 9_500_000_617;
    const STARS: u64 = 100_000_001_954;
    const SHELLS: u64 = 100_000_001_955;
    let fixture = Fixture::new().with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let rain = at(CHARACTER, RAIN);
    let here = |game: &Gameplay, actor| standing(CHARACTER, game.npc_table().unwrap().actor_position(actor).unwrap());
    let use_prop = |game: &mut Gameplay, player: &CharacterState, actor, flag, time| {
        let mut packet = npc_interact(actor);
        packet[12] = flag;
        send(game, player, &packet, time)
    };
    let launch = |game: &mut Gameplay, actor, label, flag, time| {
        let player = here(game, actor);
        let menu = use_prop(game, &player, actor, flag, time);
        assert_eq!(find_menu_option(&menu, TALK_LABEL), None);
        let chosen = npc_select(actor, menu_option(&menu, label));
        let offer = send(game, &player, &chosen, time + 1);
        let card = offer.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).unwrap();
        let mut go = vec![39, 0, 5];
        go.extend(&card[3..7]);
        go.extend([255; 8]);
        send(game, &player, &go, time + 2)
    };
    let turn_in = |game: &mut Gameplay, quest, text, reward, now| {
        talk(game, &rain, RAIN, now);
        assert_eq!(pending_turnin(game), Some(quest));
        release_end_screen(game, &rain, quest, RAIN, text, now + 2);
        finish_quest(game, &rain, quest, ADVENTURER, reward, 0, now + 4);
    };
    let mut now = 1_000;
    offer(&mut game, &rain, RAIN, 3_951_316, now);
    accept(&mut game, &rain, 3_951_316, now + 5);
    now += 100;
    pick(&mut game, CHARACTER, &pickups("quest-rainchaser-s-pet-turtle")[0], &mut now);
    assert_eq!(counts(&game, 3_951_316), [1, 0]);
    turn_in(&mut game, 3_951_316, 416261, 15, now + 100);
    for (quest, actor, label, seconds, goals, trips, payout, text, reward) in [
        (3_951_427, STARS, 101154, 45_u32, &[389807, 389827][..], 4, 2, 416261, 5),
        (3_954_201, SHELLS, 389229, 60, &[389424, 389448], 6, 2, 389231, 5),
        (3_954_042, SHELLS, 389233, 110, &[389827, 389807, 389448, 389424], 12, 3, 389235, 2),
    ] {
        now += 200_000;
        let menu = interact(&mut game, &rain, RAIN, now);
        assert!(find_menu_option(&menu, label).is_none(), "game belongs to the prop");
        offer(&mut game, &rain, RAIN, quest, now + 5);
        accept(&mut game, &rain, quest, now + 10);
        let wallet = coins(&game);
        if quest == 3_954_042 {
            // Replaying Pool of Seashells cannot tick Combo's first step at the shared bucket.
            launch(&mut game, SHELLS, 389229, 1, now + 15);
            assert_eq!(counts(&game, quest), [0, 0, 0]);
            game.pet_tick(&rain, now + 61_000).unwrap();
            now += 62_000;
        }
        let started = launch(&mut game, actor, label, 0, now + 20);
        let expected = if actor == STARS { vec![0, 0] } else { vec![1, 0, 0] };
        assert_eq!(counts(&game, quest), expected);
        let rows: Vec<_> = started.replies.iter().filter(|p| p.starts_with(&[47, 0, 1]))
            .map(|p| u32::from_le_bytes(p[11..15].try_into().unwrap())).collect();
        assert_eq!(rows, goals);
        let mut clock = vec![47, 0, 10];
        clock.extend(seconds.to_le_bytes());
        assert!(started.replies.contains(&clock));
        let mut props: Vec<_> = started.replies.iter().filter(|p| p.starts_with(&[35, 0, 2, 0]))
            .map(|p| parse_add_npc(p).unwrap()).filter(|a| matches!(a.model_id, 859 | 860)).collect();
        assert_eq!(props.len(), trips);
        let stars = props.iter().filter(|p| p.model_id == 859).count();
        assert_eq!(stars, match trips { 4 => 4, 6 => 0, _ => 6 });
        if trips == 12 {
            props.sort_by_key(|p| (p.actor_id & 0xff, p.model_id));
        }
        for (i, object) in props.iter().enumerate() {
            now += 1_000;
            let pos = standing(CHARACTER, object.position[..3].try_into().unwrap());
            let (right, wrong) = if object.model_id == 859 { (STARS, SHELLS) } else { (SHELLS, STARS) };
            let right_pos = here(&game, right);
            let wrong_pos = here(&game, wrong);
            let grabbed = use_prop(&mut game, &pos, object.actor_id, 1, now);
            assert!(grabbed.replies.iter().any(|p| p.starts_with(&[35, 0, 3, 0])));
            assert_eq!(counts(&game, quest), expected);
            assert_eq!(coins(&game), wallet);
            if i == 0 {
                let other = &props[1];
                let there = standing(CHARACTER, other.position[..3].try_into().unwrap());
                let second = use_prop(&mut game, &there, other.actor_id, 0, now + 1);
                assert!(!second.replies.iter().any(|p| p.starts_with(&[35, 0, 3, 0])));
                let far = use_prop(&mut game, &wrong_pos, right, 0, now + 2);
                let mismatch = use_prop(&mut game, &wrong_pos, wrong, 1, now + 3);
                let walk = game.pet_tick(&right_pos, now + 4).unwrap_or_default();
                for out in [far, mismatch, walk] {
                    assert!(!out.replies.iter().any(|p| p.starts_with(&[47, 0, 2])));
                }
            }
            let returned = use_prop(&mut game, &right_pos, right, (i & 1) as u8, now + 5);
            assert!(returned.replies.iter().any(|p| p.starts_with(&[47, 0, 2])));
            let verdict = returned.replies.iter().find(|p| p.starts_with(&[39, 0, 18]));
            assert_eq!(verdict.map(|p| p[15]), (i + 1 == trips).then_some(1));
        }
        assert_eq!(coins(&game), wallet + payout);
        let mut won = expected;
        let win_index = won.len() - 2;
        won[win_index] = 1;
        assert_eq!(counts(&game, quest), won);
        turn_in(&mut game, quest, text, reward, now + 100);
        assert_eq!(coins(&game), wallet + payout + reward);
        game = fixture.game(Some(serde_json::from_slice(&saved(&game)).unwrap()));
        now += 500;
        let replay = launch(&mut game, actor, label, 1, now);
        assert!(replay.replies.contains(&clock));
        let lost = game.pet_tick(&rain, now + 2 + u64::from(seconds) * 1000).unwrap();
        assert!(lost.replies.iter().any(|p| p.starts_with(&[39, 0, 18]) && p[15] == 0));
        assert_eq!(coins(&game), wallet + payout + reward);
        assert_eq!(quest_status(&game, quest), QuestStatus::Completed);
    }
}

fn dialogue_body(outcome: &Outcome) -> u32 {
    let packet = outcome
        .replies
        .iter()
        .find(|packet| packet.starts_with(&[26, 0, 3, 0]))
        .expect("a Talk answers 26/3");
    decode_dialogue_26_3(packet)
        .expect("the 26/3 decodes")
        .initial_dwords[0]
}

fn accept_quest(game: &mut Gameplay, guid: u64, quest: &Quest, now: &mut u64) {
    let giver = at(guid, quest.giver);
    let offered = offer(game, &giver, quest.giver, quest.id, *now);
    let card = offered
        .replies
        .iter()
        .find(|packet| has_family(packet, 49, 1, Some(quest.id)))
        .and_then(|packet| decode_quest_offer_49_1(packet).ok())
        .expect("the 49/1 card decodes");
    assert_eq!(
        [
            card.name_string_id,
            card.intro_text_string_id,
            card.description_string_id
        ],
        quest.card,
        "quest {}: 49/1 title, intro and description",
        quest.id
    );
    accept(game, &giver, quest.id, *now + 2);
    *now += 10;
}

fn do_step(game: &mut Gameplay, guid: u64, quest: &Quest, index: usize, now: &mut u64) {
    let outcome = match quest.steps[index] {
        Step::Visit(point) => game
            .on_location(&standing(guid, point), *now)
            .expect("the visit position is accepted"),
        Step::Talk(npc, body) => {
            let talked = talk(game, &at(guid, npc), npc, *now);
            assert_eq!(
                dialogue_body(&talked),
                body,
                "quest {} step {}: the NPC's 26/3 line",
                quest.id,
                index + 1
            );
            talked
        }
        Step::Conversation(npc, body) => {
            let talked = talk(game, &at(guid, npc), npc, *now);
            assert_eq!(
                dialogue_body(&talked),
                body,
                "quest {} step {}: the NPC's first conversation line",
                quest.id,
                index + 1
            );
            // T543: the Talk opens the quiz; the last answer completes the step.
            answer_quiz(game, &at(guid, npc), *now + 2);
            assert_eq!(counts(game, quest.id)[index], 1);
            *now += 10;
            return;
        }
    };
    assert!(
        outcome.changed,
        "quest {} step {} did not advance",
        quest.id,
        index + 1
    );
    assert_eq!(counts(game, quest.id)[index], 1);
    *now += 10;
}

/// T543: Brenna's quiz (3000323 goal 1). Line 93464's continue row is 1, the
/// Diggy question's correct row is 2, its "correct" line is row 1, and the
/// Seaspray question's correct row is 3.
fn answer_quiz(game: &mut Gameplay, character: &CharacterState, now: u64) {
    for (index, (row, text_id)) in [(1, 93_466), (2, 93_470), (1, 93_474)]
        .into_iter()
        .enumerate()
    {
        let answered = send(game, character, &dialogue_choice(row), now + index as u64);
        assert_eq!(
            dialogue_body(&answered),
            text_id,
            "Brenna's next line after answer {index}"
        );
    }
    let finished = send(game, character, &dialogue_choice(3), now + 3);
    assert!(
        finished
            .replies
            .iter()
            .any(|packet| packet == &[26, 0, 4, 0]),
        "the last answer closes Brenna's dialog"
    );
    assert!(
        objective_complete(&finished, 3_000_323, 1),
        "the quiz completes objective 1 only after its last line"
    );
    assert!(
        finished
            .replies
            .iter()
            .all(|packet| !has_family(packet, 49, 3, None)),
        "a conversation never adds a quest"
    );
}

fn turn_in(game: &mut Gameplay, guid: u64, quest: &Quest, now: &mut u64) {
    let turnin = at(guid, quest.turnin);
    let talked = talk(game, &turnin, quest.turnin, *now);
    assert!(talked.changed, "quest {}: the final Talk", quest.id);
    assert_eq!(pending_turnin(game), Some(quest.id));
    let end = release_end_screen(
        game,
        &turnin,
        quest.id,
        quest.turnin,
        quest.end_text,
        *now + 2,
    );
    assert_eq!(end_screen_reward(&end), (COINS, quest.xp));
    finish_quest(
        game,
        &turnin,
        quest.id,
        ADVENTURER,
        COINS,
        quest.xp,
        *now + 4,
    );
    *now += 10;
}

fn run(game: &mut Gameplay, guid: u64, quest: &Quest, now: &mut u64) {
    accept_quest(game, guid, quest, now);
    for index in 0..quest.steps.len() {
        do_step(game, guid, quest, index, now);
    }
    turn_in(game, guid, quest, now);
}

#[test]
fn seaside_tour_runs_in_order_and_pays_once() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let (coins_before, xp_before) = (coins(&game), profile_xp(&game, ADVENTURER));
    let mut now = 1_000;
    for quest in TOUR {
        run(&mut game, CHARACTER, quest, &mut now);
    }
    assert_eq!(coins(&game), coins_before + 120);
    assert_eq!(profile_xp(&game, ADVENTURER), xp_before + 100);
    for quest in TOUR {
        assert_eq!(quest_status(&game, quest.id), QuestStatus::Completed);
    }
    let cole = at(CHARACTER, COLE);
    assert_packet_changes_nothing(
        &mut game,
        &cole,
        &quest_end_reply(TESTING.id),
        now,
        "a duplicate 49/14",
    );
    assert_no_offer(&mut game, &cole, COLE, &mut now, "Cole after the tour");
}

#[test]
fn next_tour_quest_waits_for_the_last() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let cole = at(CHARACTER, COLE);
    let mut now = 1_000;
    assert_no_offer(&mut game, &cole, COLE, &mut now, "Cole before Welcome");
    let forged = quest_reply(OLDEST.id, true);
    assert_packet_changes_nothing(&mut game, &cole, &forged, now, "a forged 49/2");

    accept_quest(&mut game, CHARACTER, &WELCOME, &mut now);
    assert_packet_changes_nothing(&mut game, &cole, &forged, now, "a 49/2 mid-Welcome");
    for index in 0..WELCOME.steps.len() {
        do_step(&mut game, CHARACTER, &WELCOME, index, &mut now);
    }
    turn_in(&mut game, CHARACTER, &WELCOME, &mut now);

    // Cole now offers The Oldest Building, never the tour quest after it.
    offer(&mut game, &cole, COLE, OLDEST.id, now);
    assert_packet_changes_nothing(
        &mut game,
        &cole,
        &quest_reply(TOURING.id, true),
        now + 10,
        "a forged 49/2 for Touring Seaside",
    );
}

#[test]
fn visit_points_need_the_radius() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    accept_quest(&mut game, CHARACTER, &WELCOME, &mut now);
    let east = |metres: f32| standing(CHARACTER, [GAZEBO[0] + metres, GAZEBO[1], GAZEBO[2]]);

    let mut wrong_zone = standing(CHARACTER, GAZEBO);
    wrong_zone.zone_id = 2;
    for (refused, label) in [(east(15.1), "just outside 15 m"), (wrong_zone, "zone 2")] {
        let before = saved(&game);
        let moved = game
            .on_location(&refused, now)
            .expect("a position is accepted");
        assert!(!moved.changed, "{label} credited the visit");
        assert_eq!(saved(&game), before, "{label} changed the save");
        now += 10;
    }

    let visited = game.on_location(&east(14.9), now).expect("inside 15 m");
    assert!(visited.changed);
    assert!(objective_complete(&visited, WELCOME.id, 1));
    assert_eq!(counts(&game, WELCOME.id), [1, 0, 0]);

    let before = saved(&game);
    let again = game.on_location(&standing(CHARACTER, GAZEBO), now + 10);
    assert!(!again.expect("re-entry is accepted").changed);
    assert_eq!(saved(&game), before, "re-entering counted again");
}

#[test]
fn feminine_touch_completes() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let (coins_before, xp_before) = (coins(&game), profile_xp(&game, ADVENTURER));
    let mut now = 1_000;
    accept_quest(&mut game, CHARACTER, &FEMININE, &mut now);
    // The goals are ordered: Emuzz before Tazinna is the wrong NPC.
    let emuzz = at(CHARACTER, EMUZZ);
    assert_no_offer(&mut game, &emuzz, EMUZZ, &mut now, "Emuzz first");
    for index in 0..FEMININE.steps.len() {
        do_step(&mut game, CHARACTER, &FEMININE, index, &mut now);
    }
    turn_in(&mut game, CHARACTER, &FEMININE, &mut now);
    assert_eq!(coins(&game), coins_before + COINS);
    assert_eq!(profile_xp(&game, ADVENTURER), xp_before + FEMININE.xp);
}

#[test]
fn progress_survives_reconnect() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    run(&mut game, CHARACTER, &WELCOME, &mut now);
    run(&mut game, CHARACTER, &OLDEST, &mut now);
    accept_quest(&mut game, CHARACTER, &TOURING, &mut now);

    // Ordered goals: the Boardwalk before the fortune teller does not count.
    let boardwalk = game.on_location(&standing(CHARACTER, BOARDWALK), now);
    assert!(!boardwalk.expect("the Boardwalk is accepted").changed);
    do_step(&mut game, CHARACTER, &TOURING, 0, &mut now);

    let mut game = fixture.reload_serialized(&game);
    assert_eq!(quest_status(&game, TOURING.id), QuestStatus::Active);
    assert_eq!(counts(&game, TOURING.id), [1, 0, 0, 0]);
    for index in 1..TOURING.steps.len() {
        do_step(&mut game, CHARACTER, &TOURING, index, &mut now);
    }
    turn_in(&mut game, CHARACTER, &TOURING, &mut now);
}

#[test]
fn early_turn_in_is_refused() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, ADVENTURER);
    let cole = at(CHARACTER, COLE);
    let mut now = 1_000;
    accept_quest(&mut game, CHARACTER, &WELCOME, &mut now);
    do_step(&mut game, CHARACTER, &WELCOME, 0, &mut now);

    // Spritzy's step is open: Cole neither credits nor opens the end screen.
    assert_no_offer(&mut game, &cole, COLE, &mut now, "Cole with a step open");
    assert_eq!(counts(&game, WELCOME.id), [1, 0, 0]);
    assert_eq!(pending_turnin(&game), None);

    // Cole's menu lists the 3000320 turn-in (`quests_accepted`); choosing it is refused.
    let before = saved(&game);
    let menu = interact(&mut game, &cole, COLE, now);
    let choice = menu_option(&menu, WELCOME.card[0]);
    if let Ok(chosen) = game.handle_in_world(&npc_select(COLE, choice), &cole, now + 1) {
        assert!(!chosen.changed, "the menu turn-in changed gameplay");
        assert!(
            !chosen
                .replies
                .iter()
                .any(|packet| has_family(packet, 49, 13, None))
        );
    }
    assert_eq!(saved(&game), before, "the menu turn-in changed the save");

    let forged = quest_end_reply(WELCOME.id);
    assert_packet_changes_nothing(&mut game, &cole, &forged, now + 10, "an early 49/14");
}

#[test]
fn xp_goes_to_adventurer_with_another_job_active() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut game = player(&fixture, CHARACTER, MINER);
    let miner_before = profile_xp(&game, MINER);
    let mut now = 1_000;
    run(&mut game, CHARACTER, &FEMININE, &mut now);
    assert_eq!(active_job(&game), MINER);
    assert_eq!(profile_xp(&game, MINER), miner_before);
}

#[test]
fn two_players_are_independent() {
    let fixture = Fixture::minimal(CHARACTER);
    let mut a = player(&fixture, CHARACTER, ADVENTURER);
    let mut b = player(&fixture, OTHER, ADVENTURER);
    let mut now = 1_000;
    accept_quest(&mut a, CHARACTER, &WELCOME, &mut now);
    accept_quest(&mut b, OTHER, &WELCOME, &mut now);
    let b_before = saved(&b);
    for index in 0..WELCOME.steps.len() {
        do_step(&mut a, CHARACTER, &WELCOME, index, &mut now);
    }
    turn_in(&mut a, CHARACTER, &WELCOME, &mut now);
    assert_eq!(saved(&b), b_before, "A's run changed B");
    assert_eq!(counts(&b, WELCOME.id), [0, 0, 0]);

    // B's own run still pays B, once.
    let b_coins = coins(&b);
    for index in 0..WELCOME.steps.len() {
        do_step(&mut b, OTHER, &WELCOME, index, &mut now);
    }
    turn_in(&mut b, OTHER, &WELCOME, &mut now);
    assert_eq!(coins(&b), b_coins + COINS);
    assert_eq!(quest_status(&a, WELCOME.id), QuestStatus::Completed);
}
