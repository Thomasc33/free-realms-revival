//! Fight the shipped waves to their exit, even after the quest counter fills.
//! The position is supplied at each target; this does not certify pathfinding.
use super::*;
use npc_quest_chain::{counts, enemy_hp, send};
use osfr_tools::encounter::{EncounterPhase, director::{self, entrances::Table, fight::{Fight, Side}}};
use std::sync::LazyLock;

#[path = "claw.rs"]
mod claw;
#[path = "world_hunts.rs"]
mod world_hunts;

static DOORS: LazyLock<Table> = LazyLock::new(|| Table::load(&content_dir()).unwrap().unwrap());
static FIGHTS: LazyLock<Vec<Fight>> = LazyLock::new(|| director::load_dir(&content_dir()).unwrap());

// Each defeat objective has a reachable world entrance, in journal order.
const ROUTES: &[(u32, &[u32])] = &[
    (3010007, &[14010]), (3030007, &[14017]), (3030017, &[14010]),
    (3030028, &[14022]), (3030031, &[13035, 14033]), (3030032, &[14016]),
    (3110008, &[14055, 12365, 13035]), (3160003, &[14061]), (3160007, &[14010]),
    (3957300, &[14021]), (3957337, &[14069]), (3957357, &[14052]),
    (3957391, &[14061]), (3957410, &[13035]), (3957511, &[14069]),
    (3957562, &[14073]), (3957565, &[14074]), (3957586, &[14055]),
    (3957612, &[14061]), (3957750, &[14059]), (3958723, &[14096]), (3958725, &[14033]),
];

const BOSS_ROUTES: &[(u32, &[u32])] = &[
    (3030015, &[14018]), (3150012, &[14076, 14077, 14030]),
    (3957607, &[13002]), (3957335, &[14057]), (3160029, &[14057]), (3957765, &[14034]),
    (3110003, &[14013, 14013, 14013]), (3958492, &[14013, 14013, 14013]),
    (3958523, &[14006]), (CONSUMED, &[14105]),
    (3160028, &[14067]), (3958564, &[14067]), (3958629, &[13077]), (3958724, &[14013]),
    (3958726, &[14016]),
];

const CLEARS: &[(u32, &[u32])] = &[
    (3000024, &[14080]), (3000032, &[12340]), (3000041, &[13007]),
    (3030005, &[12400]), (HEWEYS_ESCAPE, &[13074]),
    (3110015, &[14045]), (3110017, &[14037]),
    (3958513, &[14028]), (3958520, &[14013]), (3160027, &[14075]),
    (3958644, &[13076]), (3000048, &[14120]), (3000049, &[14121]), (LAST_HOPE, &[14122, 14122]),
];

const LAST_HOPE: u32 = 3_000_050;

/// The story moves Eggert to the graveyard and takes Geoffrey out of the palace, but not before
/// his two errands outside the story can be taken and handed in.
#[test]
fn chapter_one_ends_with_the_queen_cured_and_geoffrey_gone() {
    const CAMP_EGGERT: u64 = 9_000_000_315;
    const GRAVE_EGGERT: u64 = 9_500_006_001;
    const SERGEANT: u64 = 9_500_006_002;
    const GEOFFREY: u64 = 9_000_000_330;
    const ERRANDS: [u32; 2] = [3_000_030, 3_000_031];
    const EGGERTS_ERRAND: u32 = 3_950_234;
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3_000_046]);
    let done = || QuestProgress { status: QuestStatus::Completed, counts: vec![1] };
    state.npc_quests.as_mut().unwrap().quests.insert(EGGERTS_ERRAND, done());
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    let nodes = std::cell::OnceCell::new();
    let (at, _) = book.giver(CHARACTER, GEOFFREY).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    let cast = |c: &mut Client| {
        let shown = |c: &mut Client, npc: u64| {
            let (at, actor) = shipped().giver(CHARACTER, npc).unwrap();
            c.game.update_npc_visibility(&at).unwrap();
            c.game.npc_model(actor).is_some()
        };
        [CAMP_EGGERT, GRAVE_EGGERT, SERGEANT, GEOFFREY].map(|npc| shown(c, npc))
    };
    // Who stands in the world once each quest is done.
    for (id, expected) in [
        (3_000_046, [true, false, false, true]),
        (3_000_047, [false, true, false, true]),
        (3_000_048, [false, true, false, true]),
        (3_000_049, [true, false, false, true]),
        (LAST_HOPE, [true, false, false, true]),
    ] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert_eq!(cast(&mut client), expected, "after {id}");
    }
    // The first errand was never taken, the second waits for its hand-in.
    let (at, geoffrey) = book.giver(CHARACTER, GEOFFREY).unwrap();
    client.at = at;
    let offers = client.walk(geoffrey, None).unwrap();
    assert_eq!(offers.iter().map(|offer| offer.1.quest_id).collect::<Vec<_>>(), [ERRANDS[0]]);
    let mut state = client.game.state();
    let quests = &mut state.npc_quests.as_mut().unwrap().quests;
    quests.insert(ERRANDS[0], QuestProgress { status: QuestStatus::Completed, counts: Vec::new() });
    quests.insert(ERRANDS[1], QuestProgress { status: QuestStatus::Active, counts: vec![1, 1, 1, 1, 1, 0] });
    client.game = fixture.game(Some(state));
    assert!(cast(&mut client)[3], "the second errand is open");
    assert!(matches!(client.step(geoffrey), Ok(Step::TurnIn(id)) if id == ERRANDS[1]));
    client.send(quest_end_reply(ERRANDS[1])).unwrap();
    assert_eq!(quest_status(&client.game, ERRANDS[1]), QuestStatus::Completed);
    assert!(!cast(&mut client)[3], "nothing keeps him");
    // Eggert stays at his camp as well while his own errand can still be taken.
    let mut state = client.game.state();
    let quests = &mut state.npc_quests.as_mut().unwrap().quests;
    quests.remove(&EGGERTS_ERRAND);
    quests.remove(&3_000_049);
    quests.remove(&LAST_HOPE);
    client.game = fixture.game(Some(state));
    assert_eq!(cast(&mut client)[..2], [true, true]);
}

/// On a live server the shared world draws battle starters for everybody. One that hangs on the
/// player's own quest must stay a person to talk to until that quest reaches the battle.
#[test]
fn a_shared_world_leaves_quest_starters_to_the_player() {
    const GEOFFREY: u64 = 9_000_000_330;
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let (mut state, _) = shipped().eligible(&fixture.game(None).state(), &[LAST_HOPE]);
    seed_active_profile(&mut state, 43, &[]);
    state.npc_quests.as_mut().unwrap().quests.insert(LAST_HOPE,
        QuestProgress { status: QuestStatus::Active, counts: vec![1, 0, 0, 0, 0, 0] });
    let (at, _) = shipped().giver(CHARACTER, GEOFFREY).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    let field = client.game.take_shared_fields().unwrap();
    assert!(field.interest_candidates(false).iter().all(|actor| actor.guid != GEOFFREY));
    let click = client.send(npc_interact(GEOFFREY)).unwrap();
    assert!(click.shared_field.is_none());
    menu_option(&click, TALK_LABEL);
}

/// The cultists' battle marker enters like the doors and roaming fights: with the client's 634
/// notice and in the player's fighting job. A player without one gets the client's advice (76893).
#[test]
fn the_cultists_marker_switches_the_job_or_says_where_to_get_one() {
    const CULTIST: u64 = 100_001_231_100;
    const ADVENTURER: i32 = 1;
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let at = character_at_for(CHARACTER, 0, [-888.0, -33.5, -376.0]);
    let start = |jobs: &[i32], knocked_out: bool| {
        let mut state = fixture.game(None).state();
        let profiles = state.profiles.as_mut().unwrap();
        profiles.active = ADVENTURER;
        profiles.unlocked = jobs.iter().copied().collect();
        let mut game = fixture.game(Some(state));
        game.initialize_world(&at, 1000).unwrap();
        let card = send(&mut game, &at, &npc_interact(CULTIST), 1100);
        if knocked_out {
            game.receive_field_damage(u32::MAX, 1150, true).unwrap();
        }
        let details = card.replies.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).expect("the card");
        let go = send(&mut game, &at, &quest_battle::battle::go(details), 1200);
        (game.state().profiles.unwrap().active, go)
    };
    let (job, go) = start(&[ADVENTURER, 43], false);
    assert!(go.zoning.is_some());
    assert_eq!(job, 43);
    assert_eq!(go.replies.iter().filter(|p| p.starts_with(&[41, 0, 120, 0])).count(), 1);
    // A Go that cannot start leaves the job alone.
    let (job, go) = start(&[ADVENTURER, 43], true);
    assert!(go.zoning.is_none() && npc_quest_chain::said(&go, "knocked out"));
    assert_eq!(job, ADVENTURER);
    let (job, go) = start(&[ADVENTURER], false);
    assert!(go.zoning.is_none());
    assert_eq!(job, ADVENTURER);
    // 103: the client shows its own text by id.
    assert!(go.replies.iter().any(|p| p.starts_with(&[103, 0]) && p[2..6] == 76_893_i32.to_le_bytes()));
}

const SECRET_INGREDIENT: u32 = 3_958_158;
const EYE: u32 = 3_958_528;
const EGGS: u32 = 3_958_529;
const RUMOR: u32 = 3_958_530;
const THEORY: u32 = 3_958_531;
const EXPERTISE: u32 = 3_958_532;
const BOG_LOG: u32 = 3_958_533;
const CONSUMED: u32 = 3_958_534;
const DEAD_ENDS: u32 = 3_958_535;
const RISKY_RESEARCH: u32 = 3_090_030;
const MAC_ARTIFACT: u32 = 3_958_645;
const TOMMY_RESEARCH: u32 = 3_958_654;
const SAMPLES: &[(u32, &[u32])] = &[
    (3010013, &[13041]), (3010014, &[13075, 13075]),
    (3957980, &[14013]),
    (3957859, &[14001]), (3090020, &[13007]), (3090025, &[14079]), (3150024, &[14072, 14008]),
    (3090012, &[14041]), (RISKY_RESEARCH, &[14064]), (3090031, &[14034]),
    (3958566, &[14029]), (3958539, &[14034]), (3958540, &[14034]),
    (3950218, &[14057]), (3958027, &[14057]), (3958550, &[14050]),
    (3958551, &[14050, 14050]), (3958560, &[14067]), (3958561, &[14067]),
    (3090032, &[13050, 13050]),
    (3090024, &[13052; 7]), (3958590, &[13052]), (3958591, &[13052]),
    (3958570, &[14023]), (3958571, &[14023]), (3958572, &[14023; 3]),
    (3958600, &[14039]), (3958605, &[14039]),
    (3958621, &[13077; 2]), (3958624, &[13077]), (3958625, &[13077]),
    (3958632, &[13077]), (3958652, &[13077]),
    (MAC_ARTIFACT, &[13076]), (3958649, &[13076]), (TOMMY_RESEARCH, &[13076]),
    (SECRET_INGREDIENT, &[14029]), (EYE, &[14072]), (EGGS, &[14072]), (THEORY, &[14072]),
];
const CRYSTALS: u32 = 3_957_936;
const COMBATING_THE_CRAY: u32 = 3_958_525;
const CAVE: &[(u32, &[u32])] = &[
    (3010016, &[14007]), (3030020, &[14007]), (3110005, &[14007; 3]),
    (3957622, &[14007]), (3957912, &[14007]), (CRYSTALS, &[14007]), (COMBATING_THE_CRAY, &[14007]),
];

const HUNTS: &[(u32, &[u32])] = &[
    (3110009, &[13003]), (3110010, &[14025]), (3160025, &[14106, 14047]),
    (3000061, &[13041]),
    (3090014, &[13041, 14029]),
    (3110021, &[14047]),
    (3150006, &[14043, 14022]),
    (3150023, &[14034, 14034, 14096]),
    (3030025, &[14099]), (3030026, &[14057]), (3090019, &[14057]),
    (3957924, &[14057]), (3958541, &[14057]), (3958562, &[13050]),
    (3958592, &[13052]), (3958593, &[13052]),
    (3160018, &[14044, 14044, 14045]), (3160020, &[13019]), (3160022, &[14025]),
    (3958573, &[14023, 14024, 14016]), (3160031, &[14023, 14023, 13072]),
    (3958563, &[14003, 14003, 14003, 14003]),
    (3958565, &[14029]), (3958538, &[14029]),
    (3110025, &[14049, 14050, 14050]),
    (3957299, &[14003, 14016]),
    (3957319, &[14003]),
    (3957451, &[14066]),
    (3957514, &[14070, 14070]),
    (3958139, &[14042]),
    (3958100, &[14029]),
    (3958491, &[14029]),
];

const FIELD_RUNS: &[(u32, &[u32])] = &[
    (3090008, &[12301]),
    (3090015, &[14017]),
    (3110002, &[96]),
    (3957951, &[12302]),
    (3160011, &[14091, 96, 12302]),
    (3150014, &[14003]),
    (3150011, &[14087, 14087, 14085]), (3010020, &[14006]),
];

// Kazuo's shards, Cargug's list, Ty's two hunts, Fastvi's villagers and the event battles.
const LATER: &[(u32, &[u32])] = &[
    (3958601, &[14057]), (3958602, &[13052]), (3958603, &[14012]), (3958604, &[13032]),
    (3958606, &[14024]), (3958607, &[13050]), (3958608, &[14008]),
    (3958611, &[14011]), (3958612, &[14100]), (3958613, &[14090]), (3958614, &[14050]),
    (3958615, &[14067]), (3958616, &[13007]), (3958617, &[14075]), (3958618, &[14104]),
    (3958711, &[14001]), (3958712, &[14008]), (VILLAGERS, &[14016]),
    (3957927, &[14116]), (3958510, &[14115]), (3958536, &[14115]), (3958537, &[14116]),
    (3958716, &[14028]), (3958721, &[12303]),
];
const VILLAGERS: u32 = 3_958_715;

#[test]
fn later_hunts_and_event_battles_reach_their_own_end_screen_and_pay_once() {
    check_battles(LATER, "later hunt or event battle");
}

/// Smitty's briefing and sale before this Talk are `tests/npc_shop_stock.rs`.
#[test]
fn paying_your_dues_ends_with_the_handle_back_at_its_giver() {
    const DUES: u32 = 3_030_043;
    let fixture = battle_fixture().with_bulk_quests();
    let book = shipped();
    let quest = &book.records[&DUES];
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[DUES]);
    seed_active_profile(&mut state, 43, &[]);
    npc_quest_chain::seed_quest(&mut state, DUES, QuestStatus::Active, &[10, 10, 1, 1, 0]);
    let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    npc_quest_chain::talk(&mut client.game, &client.at, giver, client.now);
    npc_quest_chain::release_end_screen(
        &mut client.game, &client.at, DUES, giver, quest.end_text_string_id, client.now + 2,
    );
    assert!(client.send(quest_end_reply(DUES)).unwrap().changed);
    assert_eq!(quest_status(&client.game, DUES), QuestStatus::Completed);
}

// Visit a second fight with the same enemy before the actual destination.
const DROPS: &[(u32, &[u32])] = &[
    (3090009, &[14043]), (3090010, &[14029]), (3957502, &[14043]), (3957507, &[13003]),
    (3957541, &[13072]), (3958504, &[14027]), (3958506, &[14075]), (3958507, &[14006]),
];

fn drop_kinds(id: u32) -> &'static [u32] {
    match id {
        3090009 => &[1404301, 1404313],
        3090010 => &[1402901, 1402902, 1402903, 1402919],
        3957502 => &[1404301, 930012],
        3957507 => &[1300319],
        3957541 => &[930072],
        3958504 => &[950061],
        3958506 => &[1407501],
        3958507 => &[930038, 930008, 950015],
        _ => &[],
    }
}

#[test]
fn dungeon_drops_credit_their_own_fight_and_pay_once() {
    check_battles(DROPS, "encounter drops");
}

pub(super) fn route(id: u32) -> Option<&'static [u32]> {
    match id {
        3030012 => return Some(&[12365]),
        3030023 => return Some(&[14025]),
        3030022 => return Some(&[14010, 14038, 14038]),
        3030036 => return Some(&[14040, 14041]),
        3030038 => return Some(&[14112]),
        3030040 => return Some(&[14008]),
        3030042 => return Some(&[14008, 14008, 14008, 14052]),
        3010010 => return Some(&[14017, 13003, 13003, 13003]),
        3010026 => return Some(&[14050]),
        3010027 => return Some(&[14011]),
        3010028 => return Some(&[14012, 14012]),
        3010031 => return Some(&[14011, 14012]),
        3010032 => return Some(&[14003]),
        3010033 => return Some(&[14119]),
        3010034 => return Some(&[14008]),
        3150002 => return Some(&[14055]),
        3150003 => return Some(&[14013]),
        3090002 => return Some(&[13003]),
        3110011 => return Some(&[14044]),
        3110014 => return Some(&[14006, 14083]),
        3110019 => return Some(&[14082, 14037, 14037, 14037]),
        3110023 => return Some(&[14016]),
        3160012 => return Some(&[14013]),
        3160014 => return Some(&[14118]),
        3160015 => return Some(&[14037]),
        3160032 => return Some(&[14072]),
        3160033 => return Some(&[14003]),
        _ => {}
    }
    [ROUTES, BOSS_ROUTES, CLEARS, CAVE, SAMPLES, HUNTS, FIELD_RUNS, LATER, DROPS, world_hunts::ROUTES, story_lines::ROUTES]
        .into_iter().flatten().find(|r| r.0 == id).map(|r| r.1)
}

#[test]
fn field_hunts_reach_their_own_end_screen_and_pay_once() {
    check_battles(FIELD_RUNS, "field hunt");
}

#[test]
fn dungeon_hunts_reach_their_own_end_screen_and_pay_once() {
    check_battles(HUNTS, "dungeon hunt");
}

#[test]
fn cracked_claw_dailies_reach_their_own_end_screen_and_pay_once() {
    check_battles(CAVE, "Cracked Claw");
}

#[test]
fn dungeon_samples_survive_leaving_before_the_boss_and_pay_once() {
    check_battles(SAMPLES, "dungeon visits and pickups");
}

#[test]
fn mac_and_tommy_inspect_one_dais_in_separate_clicks() {
    use npc_quest_chain::{added, pickups, quest_abandon, removed, seed_quest};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    let (mut state, _) = shipped().eligible(&fixture.game(None).state(), &[MAC_ARTIFACT, TOMMY_RESEARCH]);
    seed_quest(&mut state, MAC_ARTIFACT, QuestStatus::Active, &[0, 0]);
    seed_quest(&mut state, TOMMY_RESEARCH, QuestStatus::Active, &[0, 0, 0]);
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));

    let door = DOORS.entrances.iter().find(|d| d.fight == Some(13076)).unwrap();
    let fight = FIGHTS.iter().find(|f| f.id == 13076).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), character_at_for(CHARACTER, 0, door.at));
    client.game.initialize_world(&client.at, client.now).unwrap();
    let mut arena = quest_battle::enter(&mut client.game, &client.at, door.guid, MAC_ARTIFACT, &mut client.now);
    let mac = pickups("quest-temple-precursor-artifact").remove(0);
    let tommy = pickups("quest-temple-tommy-research").remove(0);
    assert_eq!(mac.position, tommy.position);
    arena.position = mac.position;
    client.game.update_npc_visibility(&arena).unwrap();
    let visible = client.game.npc_table().unwrap().visible();
    assert!(visible.contains(&mac.guid) && !visible.contains(&tommy.guid));

    // (R) Abandoning the first inspection exposes the second without a reload,
    // but it does not bypass Venoxa or spend the second click.
    {
        let mut abandoned = client.game.clone();
        let drop = send(&mut abandoned, &arena, &quest_abandon(MAC_ARTIFACT), client.now);
        assert!(removed(&drop, mac.guid) && added(&drop, tommy.guid));
        let early = send(&mut abandoned, &arena, &npc_interact(tommy.guid), client.now + 1);
        assert!(npc_quest_chain::said(&early, "Venoxa"));
        assert_eq!(counts(&abandoned, TOMMY_RESEARCH), [0, 0, 0]);
    }

    client.kill_named(&mut arena, fight, "garros");
    client.kill_named(&mut arena, fight, "venoxa");
    arena.position = mac.position;
    client.game.update_npc_visibility(&arena).unwrap();
    client.game.take_group_credits();
    let hidden = send(&mut client.game, &arena, &npc_interact(tommy.guid), client.now + 1);
    assert!(!hidden.changed);
    assert_eq!(counts(&client.game, MAC_ARTIFACT), [0, 0]);
    assert_eq!(counts(&client.game, TOMMY_RESEARCH), [0, 0, 0]);
    let first = send(&mut client.game, &arena, &npc_interact(mac.guid), client.now + 2);
    assert!(removed(&first, mac.guid) && added(&first, tommy.guid));
    assert_eq!(counts(&client.game, MAC_ARTIFACT), [1, 0]);
    assert_eq!(counts(&client.game, TOMMY_RESEARCH), [0, 0, 0]);
    assert!(!send(&mut client.game, &arena, &npc_interact(mac.guid), client.now + 3).changed);
    let second = send(&mut client.game, &arena, &npc_interact(tommy.guid), client.now + 4);
    assert!(removed(&second, tommy.guid) && !added(&second, mac.guid));
    assert_eq!(counts(&client.game, MAC_ARTIFACT), [1, 0]);
    assert_eq!(counts(&client.game, TOMMY_RESEARCH), [1, 0, 0]);
    assert!(client.game.take_group_credits().is_empty());
}

pub(super) fn fight_step(goal: &serde_json::Value) -> bool {
    matches!(goal["kind"].as_str(), Some("defeat" | "complete_dungeon"))
        || goal["node_type"] == "quest-fragments-of-crystal-q3957936"
        || goal["node_type"].as_str().is_some_and(|key| key.starts_with("quest-vale-private-"))
        || matches!(goal["node_type"].as_str(), Some("quest-flower-sample-q3958158" | "quest-eye-of-necrosis"
            | "quest-small-spider-egg" | "quest-mysterious-rock" | "quest-clovers-gear-q3090012"
            | "quest-cray-eggs-q3090030"
            | "quest-morgan-q3950218" | "quest-bowl-of-curds-q3958027" | "quest-spider-cage-q3958550"
            | "quest-sleepy-spider-q3958551" | "quest-joey-q3958560" | "quest-dirt-pile-q3958561"
            | "quest-injured-bixie-q3090002"
            | "quest-wounded-chugawug-q3090032" | "quest-weapon-crate-q3090032"
            | "quest-vale-strange-artifact" | "quest-vale-thirty-point-buck"
            | "quest-druid-stone-q3958570" | "quest-rare-flower-q3958571"
            | "quest-eggs-q3957859" | "quest-spirit-container-q3150024"
            | "quest-mineral-water-q3957980"
            | "quest-shadow-clue-q3110011"
            | "quest-yaren-ice-q3160012"
            | "quest-morgulg-wand-q3160015"
            | "quest-dewpetal-leaves-q3090020" | "quest-stolen-paddles-q3090025"
            | "quest-vicki-arrows-q3010013" | "quest-vicki-bow-q3010014"
            | "quest-ruthenium-q3010032"
            | "quest-tanglewood-axes"
            | "quest-oasis-razorthorn-cactus" | "quest-oasis-wrecked-bike"
            | "quest-oasis-water" | "quest-oasis-scrap-wood"
            | "quest-temple-precursor-artifact" | "quest-temple-tommy-research" | "quest-temple-boril-greybeard"
            | "quest-ice-lotus-q3090031" | "quest-bixie-plans-q3958537" | "quest-snow-turnips-q3958539"))
        || (goal["kind"] == "interact_actor" && matches!(goal["actor_kind_id"].as_u64(), Some(1403410 | 1401604)))
        || (goal["kind"] == "visit_position" && matches!(goal["zone_id"].as_u64(), Some(1222 | 256671)))
        || (goal["kind"] == "use_ability" && goal["ability_id"] == 62006)
        || (goal["kind"] == "any_of" && goal["alternatives"][0]["kind"] == "complete_dungeon")
}

#[test]
fn dungeon_clears_reach_their_own_end_screen_and_pay_once() {
    check_battles(CLEARS, "dungeon completion");
}

#[test]
fn battle_quests_reach_their_own_end_screen_and_pay_once() {
    check_battles(ROUTES, "wave battle");
}

#[test]
fn boss_quests_reach_their_own_end_screen_and_pay_once() {
    check_battles(BOSS_ROUTES, "boss battle");
}

use quest_battle::add_battles;

#[test]
fn jeni_and_sampson_keep_the_investigation_in_snowhill() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3030032]);
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(11));
    let nodes = std::cell::OnceCell::new();
    let mut client = Client::new(fixture.game(Some(state)), book.giver(CHARACTER, 9_000_000_143).unwrap().0);
    let ring = |c: &Client| gateway_vendor::count_definition(c.game.inventory_state(), 75262);
    let before = ring(&client);
    for id in [3030032, 3030033, 3030034] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    }
    assert_eq!(ring(&client), before + 1);
}

pub(super) fn add_combat_kits(fixture: &Fixture) {
    for name in ["weapon_kits.json", "status_effects.json", "combat_wire.json", "power_ups.json"] {
        fixture.copy_content(name);
    }
}

#[test]
fn sampson_opens_after_his_reply_and_the_mayor_sends_us_back_to_jeni() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3030038]);
    seed_active_profile(&mut state, 43, &[11]);
    quest_loadout::equip_weapon_id(&mut state, 43, 75042);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(15));
    let (at, _) = book.giver(CHARACTER, 9_000_000_143).unwrap();
    let mut other = state.clone();
    let mut client = Client::new(fixture.game(Some(state)), at);
    let nodes = std::cell::OnceCell::new();
    assert!(!client.game.can_join_group_battle(14112));
    for id in [3030038, 3030039, 3030040] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert!(!client.game.can_join_group_battle(14112));
    }
    // Re-enter the same interaction on a different job at the duel step.
    npc_quest_chain::seed_quest(&mut other, 3030038, QuestStatus::Active, &[1, 0, 0]);
    // A reconnect on the second step restores the swords instead of the talk icon.
    let mut resumed = fixture.game(Some(other.clone()));
    let (mut point, guid) = book.giver(CHARACTER, 9_500_000_767).unwrap();
    point.zone_id = 0; // Snowhill's region is not a separate instance.
    let ready = resumed.update_npc_visibility(&point).unwrap();
    assert!(quest_marker_packets::spawn_index(&ready, guid).is_some(), "Sampson in view");
    let (icons, _) = quest_marker_packets::markers(&ready);
    assert!(icons.iter().any(|m| m.guid == guid && m.image == 24));
    other.profiles.as_mut().unwrap().active = 11;
    let (at, actor) = book.giver(CHARACTER, 9_500_000_767).unwrap();
    let mut medic = Client::new(fixture.game(Some(other)), at);
    medic.game.initialize_world(&medic.at, medic.now).unwrap();
    let refusal = medic.send(npc_interact(actor)).unwrap();
    assert!(npc_quest_chain::said(&refusal, "Put on your brawler gear"));
    assert!(!medic.game.can_join_group_battle(14112));
    assert_eq!(counts(&medic.game, 3030038), [1, 0, 0]);
}

#[test]
fn warrior_warm_up_and_four_haven_visits_lead_to_steele() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3150002]);
    seed_active_profile(&mut state, 32, &[]);
    quest_loadout::equip_weapon(&mut state, 32);
    let (at, _) = book.giver(CHARACTER, 9_000_000_076).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    let nodes = std::cell::OnceCell::new();
    for id in [3150002, 3150003, 3150004] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    }
}
#[test]
fn hive_first_aid_needs_ten_separate_patients_before_naia_sends_us_to_gordon() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3090002]);
    seed_active_profile(&mut state, 11, &[]);
    quest_loadout::equip_weapon(&mut state, 11);
    let (at, naia) = book.giver(CHARACTER, 9_000_000_161).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at.clone());
    let nodes = std::cell::OnceCell::new();
    for id in [3090002, 3090003] {
        client.at = at.clone();
        play_route(&mut client, &book.records[&id], naia, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert!(client.game.state().npc_quests.unwrap().rescues.is_empty());
    }
}

#[test]
fn hive_treatment_is_personal_and_cannot_be_farmed_by_reentering() {
    use npc_quest_chain::{pickups, quest_abandon, seed_quest};
    use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    let id = 3090002;
    let (mut state, _) = shipped().eligible(&fixture.game(None).state(), &[id]);
    seed_quest(&mut state, id, QuestStatus::Active, &[0, 0]);
    let door = DOORS.entrances.iter().find(|d| d.fight == Some(13003)).unwrap();
    let at = character_at_for(CHARACTER, 0, door.at);
    let patient = pickups("quest-injured-bixie-q3090002").remove(0);
    for job in [43, 11] {
        let mut save = state.clone();
        seed_active_profile(&mut save, job, &[]);
        quest_loadout::equip_weapon(&mut save, job);
        let mut game = fixture.game(Some(save));
        let mut now = 1000;
        game.initialize_world(&at, now).unwrap();
        let mut arena = quest_battle::enter(&mut game, &at, door.guid, id, &mut now);
        arena.position = patient.position;
        game.update_npc_visibility(&arena).unwrap();
        let cast = encode_client_request_start_ability(1, 3, Target::Guid(patient.guid));
        now += 100;
        send(&mut game, &arena, &cast, now);
        if job != 11 {
            assert_eq!(counts(&game, id), [0, 0]);
            continue;
        }
        assert_eq!(counts(&game, id), [1, 0]);
        quest_battle::leave(&mut game, &arena, &mut now);
        game = fixture.reload_serialized(&game);
        game.initialize_world(&at, now).unwrap();
        arena = quest_battle::enter(&mut game, &at, door.guid, id, &mut now);
        arena.position = patient.position;
        game.update_npc_visibility(&arena).unwrap();
        assert!(!game.npc_table().unwrap().visible().contains(&patient.guid));
        send(&mut game, &arena, &cast, now + 16_000);
        assert_eq!(counts(&game, id), [1, 0]);
        send(&mut game, &arena, &quest_abandon(id), now + 16_100);
        assert_eq!(quest_status(&game, id), QuestStatus::Abandoned);
        assert!(game.state().npc_quests.unwrap().rescues.is_empty());
    }
}

#[test]
fn bat_cave_rescue_leads_to_ty_without_requiring_a_clear_or_a_bounty() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3110011]);
    seed_active_profile(&mut state, 2, &[]);
    quest_loadout::equip_weapon_id(&mut state, 2, 75097);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(2, curves[&2].xp_for(9));
    let (at, _) = book.giver(CHARACTER, 9_000_000_047).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    let boots = |c: &Client| gateway_vendor::count_definition(c.game.inventory_state(), 76221);
    let before = boots(&client);
    let nodes = std::cell::OnceCell::new();
    for id in [3110011, 3110012] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert_eq!(boots(&client), before + 1);
        assert!(client.game.state().npc_quests.unwrap().rescues.is_empty());
    }
    let (at, ty) = book.giver(CHARACTER, 9_000_000_223).unwrap();
    client.at = at;
    client.walk(ty, Some(3110013)).unwrap();
    assert_eq!(quest_status(&client.game, 3110013), QuestStatus::Offered);
}

#[test]
fn bat_cave_distinct_rescues_survive_reload_and_abandonment_releases_them() {
    use npc_quest_chain::{pickups, quest_abandon, seed_quest};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    let id = 3110011;
    let (mut state, _) = shipped().eligible(&fixture.game(None).state(), &[id]);
    seed_quest(&mut state, id, QuestStatus::Active, &[1, 0, 0, 0]);
    let door = DOORS.entrances.iter().find(|d| d.fight == Some(14044)).unwrap();
    let at = character_at_for(CHARACTER, 0, door.at);
    let first = pickups("quest-shadow-travelers-q3110011").remove(0);
    let clue = pickups("quest-shadow-clue-q3110011").remove(0);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    for job in [43, 2] {
        let mut save = state.clone();
        seed_active_profile(&mut save, job, &[]);
        quest_loadout::equip_weapon(&mut save, job);
        save.profiles.as_mut().unwrap().experience.insert(job, curves[&job].xp_for(20));
        let mut game = fixture.game(Some(save));
        let mut now = 1000;
        game.initialize_world(&at, now).unwrap();
        let mut arena = quest_battle::enter(&mut game, &at, door.guid, id, &mut now);
        for node in [&clue, &first] {
            arena.position = node.position;
            game.update_npc_visibility(&arena).unwrap();
            now += 100;
            send(&mut game, &arena, &npc_interact(node.guid), now);
        }
        if job != 2 {
            assert_eq!(counts(&game, id), [1, 0, 0, 0]);
            continue;
        }
        assert_eq!(counts(&game, id), [1, 1, 1, 0]);
        quest_battle::leave(&mut game, &arena, &mut now);
        game = fixture.reload_serialized(&game);
        game.initialize_world(&at, now).unwrap();
        arena = quest_battle::enter(&mut game, &at, door.guid, id, &mut now);
        arena.position = first.position;
        game.update_npc_visibility(&arena).unwrap();
        assert!(!game.npc_table().unwrap().visible().contains(&first.guid));
        send(&mut game, &arena, &npc_interact(first.guid), now + 10);
        assert_eq!(counts(&game, id), [1, 1, 1, 0]);
        send(&mut game, &arena, &quest_abandon(id), now + 20);
        assert_eq!(quest_status(&game, id), QuestStatus::Abandoned);
        assert!(game.state().npc_quests.unwrap().rescues.is_empty());
    }
}

#[test]
fn ree_contracts_open_during_training_and_count_the_right_enemies_across_visits() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let nodes = std::cell::OnceCell::new();
    for (milestone, contract, level, blade) in [(3110013, 3110014, 9, 75097), (3110018, 3110019, 14, 75103)] {
        let (mut state, _) = book.eligible(&fixture.game(None).state(), &[milestone]);
        seed_active_profile(&mut state, 2, &[]);
        quest_loadout::equip_weapon_id(&mut state, 2, blade);
        state.profiles.as_mut().unwrap().experience.insert(2, curves[&2].xp_for(level));
        let (at, trainer) = book.giver(CHARACTER, book.records[&milestone].giver_npc_id).unwrap();
        let mut client = Client::new(fixture.game(Some(state)), at);
        client.walk(trainer, Some(milestone)).unwrap();
        assert!(client.send(quest_reply(milestone, true)).unwrap().changed);
        assert_eq!(counts(&client.game, milestone), [0, 0]);
        let quest = &book.records[&contract];
        let (at, ree) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, ree, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, contract), QuestStatus::Completed);
        assert_eq!(quest_status(&client.game, milestone), QuestStatus::Active);
        assert_eq!(counts(&client.game, milestone)[0], 1, "Ree is not the trainer turn-in");
    }
}

#[test]
fn eddie_offers_the_club_and_smuggler_contracts_while_training() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    for (gate, contract, level) in [(3010009, 3010010, 4), (3010030, 3010031, 15)] {
        let (mut state, _) = book.eligible(&fixture.game(None).state(), &[gate]);
        seed_active_profile(&mut state, 35, &[]);
        quest_loadout::equip_weapon(&mut state, 35);
        state.profiles.as_mut().unwrap().experience.insert(35, curves[&35].xp_for(level));
        let quest = &book.records[&contract];
        let (town, eddie) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        let mut client = Client::new(fixture.game(Some(state)), town.clone());
        assert!(client.walk(eddie, None).unwrap().iter().all(|offer| offer.1.quest_id != contract));
        let (at, trainer) = book.giver(CHARACTER, book.records[&gate].giver_npc_id).unwrap();
        client.at = at;
        client.walk(trainer, Some(gate)).unwrap();
        assert!(client.send(quest_reply(gate, true)).unwrap().changed);
        assert_eq!(counts(&client.game, gate), [0; 3]);
        client.at = town;
        play_route(&mut client, quest, eddie, &std::cell::OnceCell::new(), 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, contract), QuestStatus::Completed);
        assert_eq!(counts(&client.game, gate)[1..], [1, 0], "the trainer still needs the report");
    }
}

#[test]
fn fernando_contracts_open_during_training_and_pay_for_each_distinct_hunt() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    let book = shipped();
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    add_combat_kits(&fixture);
    let nodes = std::cell::OnceCell::new();
    for (milestone, contract, level) in [(3030021, 3030022, 4), (3030035, 3030036, 11), (3030041, 3030042, 15)] {
        let (mut state, _) = book.eligible(&fixture.game(None).state(), &[milestone]);
        seed_active_profile(&mut state, 43, &[]);
        if level == 4 {
            quest_loadout::equip_weapon(&mut state, 43);
        } else {
            // Use Sweeps at the current weapon tier, not the starter mallet in a level-13 fort.
            quest_loadout::equip_weapon_id(&mut state, 43, if level == 11 { 75036 } else { 75042 });
        }
        state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(level));
        let (at, trainer) = book.giver(CHARACTER, book.records[&milestone].giver_npc_id).unwrap();
        let mut client = Client::new(fixture.game(Some(state)), at);
        client.walk(trainer, Some(milestone)).unwrap();
        assert!(client.send(quest_reply(milestone, true)).unwrap().changed);
        assert_eq!(counts(&client.game, milestone), [0, 0, 0]);
        let quest = &book.records[&contract];
        let (at, fernando) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, fernando, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, contract), QuestStatus::Completed);
        assert_eq!(counts(&client.game, milestone)[1..], [1, 0], "training report remains separate");
    }
}

#[test]
fn merigold_to_andrew_pays_the_highroad_branch_and_requires_petras_silver() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    let book = shipped();
    let mut state = fixture.game(None).state();
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(7));
    let nodes = std::cell::OnceCell::new();
    let mut client = Client::new(fixture.game(Some(state)), book.giver(CHARACTER, 9_000_000_402).unwrap().0);
    for id in [HEWEYS_ESCAPE, 3030011, 3030012, 3030013, 3030014, 3030020, 3030021, 3030023, 3030024] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        if id == 3030011 {
            assert_eq!(giver, 9_000_000_402, "Merigold, not the older Harold offer");
        }
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    }
}

#[test]
fn yaren_needs_one_fireball_a_rescue_conversation_and_both_snowhill_reports() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3160012]);
    seed_active_profile(&mut state, 12, &[]);
    quest_loadout::equip_weapon(&mut state, 12);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(12, curves[&12].xp_for(5));
    let nodes = std::cell::OnceCell::new();
    let (at, _) = book.giver(CHARACTER, 9_000_000_324).unwrap();
    for (identity, fits, other) in [(style_card_fixture::boy(), 1687, 1642), (style_card_fixture::girl(), 1642, 1687)] {
        let mut client = Client::new(fixture.game(Some(state.clone())), at.clone());
        client.game.apply_identity(&identity).unwrap();
        let shoes = |c: &Client| [fits, other].map(|item| gateway_vendor::count_definition(c.game.inventory_state(), item));
        let [wearable, wrong] = shoes(&client);
        for id in [3160012, 3160013] {
            let quest = &book.records[&id];
            let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
            client.at = at;
            play_route(&mut client, quest, giver, &nodes, 1);
            client.game = fixture.reload_serialized(&client.game);
            client.game.apply_identity(&identity).unwrap();
            assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
            assert_eq!(shoes(&client), [wearable + 1, wrong], "one wearable pair, paid once");
        }
    }
}

/// `entrances.json` `jarvie_geomancer`: the battle marker shown during the soup quest only.
const GEOMANCER: u64 = 100_003_100_042;

#[test]
fn jarvies_soup_and_the_lost_wand_lead_back_to_osgood() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3160014]);
    seed_active_profile(&mut state, 12, &[]);
    quest_loadout::equip_weapon(&mut state, 12);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(12, curves[&12].xp_for(7));
    let nodes = std::cell::OnceCell::new();
    let (at, _) = book.giver(CHARACTER, 9_500_000_427).unwrap();
    for (identity, fits, other) in [(style_card_fixture::boy(), 12735, 12442), (style_card_fixture::girl(), 12442, 12735)] {
        let mut c = Client::new(fixture.game(Some(state.clone())), at.clone());
        c.game.apply_identity(&identity).unwrap();
        let items = |c: &Client| [fits, other, 75152].map(|id| gateway_vendor::count_definition(c.game.inventory_state(), id));
        let [legs, wrong, wands] = items(&c);
        assert_eq!(c.game.npc_model(9_600_000_315), None);
        assert_eq!(c.game.npc_model(9_000_000_154), Some(221));
        assert_eq!(c.game.npc_model(GEOMANCER), None);
        for id in [3160014, 3160015, 3160016] {
            let quest = &book.records[&id];
            let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
            c.at = at;
            play_route(&mut c, quest, giver, &nodes, 1);
            c.game = fixture.reload_serialized(&c.game);
            c.game.apply_identity(&identity).unwrap();
            assert_eq!(quest_status(&c.game, id), QuestStatus::Completed);
            assert_eq!(items(&c), [legs + 1, wrong, wands + u32::from(id >= 3160015)]);
            assert_eq!(c.game.npc_model(9_600_000_315), None);
            assert_eq!(c.game.npc_model(9_000_000_154), Some(221));
            assert_eq!(c.game.npc_model(GEOMANCER), None);
        }
        let (at, osgood) = book.giver(CHARACTER, 9_000_000_164).unwrap();
        c.at = at;
        c.walk(osgood, Some(3160017)).unwrap();
        assert_eq!(quest_status(&c.game, 3160017), QuestStatus::Offered);
    }
}

#[test]
fn lost_student_abandon_restores_the_home_student_and_closes_the_search() {
    use npc_quest_chain::{quest_abandon, seed_quest};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    let (mut state, _) = shipped().eligible(&fixture.game(None).state(), &[3160015]);
    seed_active_profile(&mut state, 43, &[12]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    let (mut soup, _) = shipped().eligible(&fixture.game(None).state(), &[3160014]);
    seed_active_profile(&mut soup, 43, &[12]);
    quest_loadout::equip_weapon(&mut soup, 43);
    soup.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    seed_quest(&mut soup, 3160014, QuestStatus::Active, &[1, 1, 0, 0, 0, 0, 0]);
    let mut other = fixture.game(Some(soup));
    let fork = character_at_for(CHARACTER, 0, [-582.0, -0.6, -741.0]);
    other.initialize_world(&fork, 1000).unwrap();
    assert_eq!(other.npc_model(GEOMANCER), Some(191));
    let card = send(&mut other, &fork, &npc_interact(GEOMANCER), 1100);
    // The quest card can be previewed; the authoritative job check is on Go.
    let details = card.replies.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).unwrap();
    let go = send(&mut other, &fork, &quest_battle::battle::go(details), 1200);
    assert!(go.zoning.is_none());
    assert!(npc_quest_chain::said(&go, "not available"));
    assert_eq!(counts(&other, 3160014), [1, 1, 0, 0, 0, 0, 0]);
    seed_quest(&mut state, 3160015, QuestStatus::Active, &[1, 0, 0, 0]);
    let mut game = fixture.game(Some(state));
    let door = DOORS.entrances.iter().find(|d| d.fight == Some(14037)).unwrap();
    let at = character_at_for(CHARACTER, 0, door.at);
    let mut now = 1000;
    game.initialize_world(&at, now).unwrap();
    assert_eq!(game.npc_model(9_600_000_315), Some(221));
    assert_eq!(game.npc_model(9_000_000_154), None);
    let mut arena = quest_battle::enter(&mut game, &at, door.guid, 3160015, &mut now);
    let chest = npc_quest_chain::pickups("quest-morgulg-wand-q3160015").remove(0);
    arena.position = chest.position;
    game.update_npc_visibility(&arena).unwrap();
    let refused = send(&mut game, &arena, &npc_interact(chest.guid), now + 10);
    assert!(npc_quest_chain::said(&refused, "mission and job"));
    assert_eq!(counts(&game, 3160015), [1, 0, 0, 0]);
    send(&mut game, &arena, &quest_abandon(3160015), now + 20);
    assert_eq!(game.npc_model(chest.guid), None);
    assert_eq!(game.npc_model(9_600_000_315), None);
    assert_eq!(game.npc_model(9_000_000_154), Some(221));
}

#[test]
fn bullseye_returns_to_talk_then_bilter_pays_for_twelve_fort_seesharps() {
    use osfr_tools::game_rules::{GameRuleSet, MembershipState, RulePolicy};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3010033]);
    seed_active_profile(&mut state, 35, &[43]);
    quest_loadout::equip_weapon(&mut state, 35);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(35, curves[&35].xp_for(20));
    let (at, bullseye) = book.giver(CHARACTER, 9_600_000_003).unwrap();
    let mut wrong = state.clone();
    npc_quest_chain::seed_quest(&mut wrong, 3010033, QuestStatus::Active, &[0, 0]);
    wrong.profiles.as_mut().unwrap().active = 43;
    wrong.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    let member = GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default());
    let mut other = fixture.game(Some(wrong));
    other.set_game_rules(member.clone());
    assert!(!other.can_join_group_battle(14119), "Brawler entered an Archer duel");
    let mut client = Client::new(fixture.game(Some(state)), at);
    let nodes = std::cell::OnceCell::new();
    for id in [3010033, 3010034] {
        client.game.set_game_rules(member.clone());
        assert!(!client.game.can_join_group_battle(14119));
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert_eq!(client.game.npc_model(bullseye), Some(425));
        assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), 11453), 1);
    }
}

#[test]
fn bullseye_exchanges_six_clusters_and_one_paid_string_for_his_bow() {
    use osfr_tools::game_rules::{GameRuleSet, MembershipState, RulePolicy};
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3010032]);
    seed_active_profile(&mut state, 35, &[]);
    quest_loadout::equip_weapon(&mut state, 35);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(35, curves[&35].xp_for(20));
    state.inventory.coins = 24_000;
    let quest = &book.records[&3010032];
    let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    client.game.set_game_rules(GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default()));
    assert_eq!(client.game.npc_model(giver), Some(425));
    play_route(&mut client, quest, giver, &std::cell::OnceCell::new(), 1);
    client.game = fixture.reload_serialized(&client.game);
    assert_eq!(quest_status(&client.game, quest.id), QuestStatus::Completed);
    let bag = client.game.inventory_state();
    assert_eq!(bag.coins, 12_000);
    assert_eq!(gateway_vendor::count_definition(bag, 45094), 0);
    assert_eq!(gateway_vendor::count_definition(bag, 48321), 1);
}

#[test]
fn ironfist_to_hailstorm_keeps_sven_missing_until_karin_receives_the_report() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3160032]);
    seed_active_profile(&mut state, 12, &[]);
    quest_loadout::equip_weapon(&mut state, 12);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(12, curves[&12].xp_for(20));
    let nodes = std::cell::OnceCell::new();
    let (at, sven) = book.giver(CHARACTER, 9_000_000_209).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at);
    assert_eq!(client.game.npc_model(sven), Some(312));
    for id in [3160032, 3160033] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        assert_eq!(client.game.npc_model(sven), (id == 3160033).then_some(312));
        // Fardreamer is an unmodeled reference, not a second outdoor actor.
        assert_eq!(client.game.npc_model(9_500_000_221), None);
    }
}

#[test]
fn michi_sends_us_to_howling_hills_only_after_catching_nenjai() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    fixture.copy_content("world_challenges.json");
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3110022]);
    seed_active_profile(&mut state, 2, &[]);
    quest_loadout::equip_weapon_id(&mut state, 2, 75103);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(2, curves[&2].xp_for(16));
    let nodes = std::cell::OnceCell::new();
    let (at, michi) = book.giver(CHARACTER, 9_000_000_151).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at.clone());
    let pieces = |c: &Client| [76250, 76254].map(|item| gateway_vendor::count_definition(c.game.inventory_state(), item));
    let before = pieces(&client);
    for id in [3110022, 3110023] {
        client.at = at.clone();
        play_route(&mut client, &book.records[&id], michi, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    }
    assert_eq!(pieces(&client), before.map(|count| count + 1));
    client.at = at;
    client.walk(michi, Some(3110024)).unwrap();
}

#[test]
fn buyers_to_bullseye_tracks_the_hidden_pair_and_both_vale_bosses() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    add_combat_kits(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3010026]);
    seed_active_profile(&mut state, 35, &[]);
    quest_loadout::equip_weapon(&mut state, 35);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(35, curves[&35].xp_for(15));
    let nodes = std::cell::OnceCell::new();
    let mut client = Client::new(fixture.game(Some(state)), book.giver(CHARACTER, 9_000_000_029).unwrap().0);
    for (id, gear) in [(3010026, &[4300, 11898][..]), (3010027, &[11364, 10816]),
                       (3010028, &[1262]), (3010029, &[10813, 1345])] {
        let q = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, q.giver_npc_id).unwrap();
        client.at = at;
        let owned = |c: &Client, item| gateway_vendor::count_definition(c.game.inventory_state(), item);
        let before: Vec<_> = gear.iter().map(|&item| owned(&client, item)).collect();
        assert_eq!(client.game.npc_model(9_500_000_229), None);
        assert_eq!(client.game.npc_model(9_500_002_006), None);
        play_route(&mut client, q, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        for (&item, old) in gear.iter().zip(before) {
            assert_eq!(owned(&client, item), old + 1, "quest {id} item {item}");
        }
    }
    // CD2oXtJ60PA 16s: Eddie checked before the player reaches rank twenty.
    let (at, bullseye) = book.giver(CHARACTER, 9_600_000_003).unwrap();
    client.at = at;
    client.walk(bullseye, Some(3010030)).unwrap();
    client.send(quest_reply(3010030, true)).unwrap();
    let (town, eddie) = book.giver(CHARACTER, 9_500_000_245).unwrap();
    npc_quest_chain::talk(&mut client.game, &town, eddie, client.now + 10);
    assert_eq!(counts(&client.game, 3010030), [0, 1, 0]);
    client.cross_rank_gate(3010030, 0, &book.records[&3010030].objectives[0]);
    npc_quest_chain::talk(&mut client.game, &client.at, bullseye, client.now + 10);
    assert_eq!(npc_quest_chain::pending_turnin(&client.game), Some(3010030));
}

#[test]
fn wizard_from_level_ten_to_fifteen_requires_both_researchers_not_the_optional_contract() {
    let fixture = battle_fixture().with_bulk_quests();
    add_battles(&fixture);
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3160017]);
    seed_active_profile(&mut state, 12, &[]);
    quest_loadout::equip_weapon(&mut state, 12);
    let nodes = std::cell::OnceCell::new();
    let mut client = Client::new(fixture.game(Some(state)), book.giver(CHARACTER, 9_000_000_164).unwrap().0);
    for id in [3160017, 3160019, 3160020, 3160021, 3160022, 3160023, 3160024] {
        let q = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, q.giver_npc_id).unwrap();
        client.at = at;
        let prize = match id {
            3160020 => Some(12120), 3160021 => Some(10842),
            3160022 => Some(11976), 3160023 => Some(10845),
            _ => None,
        };
        let count = |c: &Client, item| gateway_vendor::count_definition(c.game.inventory_state(), item);
        let expected = prize.map(|item| (item, count(&client, item) + 1));
        play_route(&mut client, q, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        if let Some((item, amount)) = expected {
            assert_eq!(count(&client, item), amount, "quest {id} after reconnect");
        }
    }
}

#[test]
fn callie_to_iliya_uses_one_journal_and_checks_each_member_card() {
    use osfr_tools::game_rules::{GameRuleSet, MembershipState, RulePolicy};

    let fixture = gathering::fixture().with_bulk_quests();
    add_battles(&fixture);
    fixture.copy_content("quest_nodes.json");
    fixture.copy_content(osfr_tools::artifact_hunt::CONTENT_FILE);
    let mut state = fixture.game(None).state();
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    let book = shipped();
    let nodes = std::cell::OnceCell::new();
    let mut client = Client::new(fixture.game(Some(state)), book.giver(CHARACTER, 9_600_000_011).unwrap().0);
    let free = || GameRuleSet::new(MembershipState::new(false, None), RulePolicy::default());
    for id in [3952076, 3958508, 3958523, 3958524, COMBATING_THE_CRAY, 3958526, 3958527,
               EYE, EGGS, RUMOR, THEORY, EXPERTISE, BOG_LOG, CONSUMED, DEAD_ENDS] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = at;
        client.game.set_game_rules(free());
        if id == BOG_LOG {
            // Vrock also offers Ore Survey to free players. Finish it on this
            // journal before checking that he withholds the members-only log.
            let survey = &book.records[&3958053];
            play_route(&mut client, survey, giver, &nodes, 1);
            assert_eq!(quest_status(&client.game, survey.id), QuestStatus::Completed);
        }
        if id == CONSUMED {
            assert_eq!(client.game.npc_model(9_500_000_042), None, "Lukov has left camp");
            assert_eq!(client.game.npc_model(9_500_002_004), None, "not searching yet");
            assert_eq!(client.game.npc_model(100_003_100_032), None);
            assert!(!client.game.can_join_group_battle(14105));
        }
        if matches!(id, 3958524 | COMBATING_THE_CRAY | EYE | EGGS | RUMOR | EXPERTISE
            | BOG_LOG | CONSUMED | DEAD_ENDS) {
            npc_quest_chain::assert_no_offer(&mut client.game, &client.at, giver, &mut client.now, "membership required");
            client.game.set_game_rules(GameRuleSet::default());
            let offers = client.walk(giver, Some(id)).unwrap();
            assert!(offers.last().unwrap().1.members_only);
            client.game.set_game_rules(free());
            client.send(quest_reply(id, true)).unwrap();
            assert_eq!(pending_offer(&client.game), None);
            assert!(!client.game.state().npc_quests.unwrap().quests.contains_key(&id));
            client.game.set_game_rules(GameRuleSet::default());
        }
        let count = |c: &Client, item| gateway_vendor::count_definition(c.game.inventory_state(), item);
        let reward = match id {
            COMBATING_THE_CRAY | RUMOR | THEORY => Some((3021, 5)),
            EXPERTISE => Some((3023, 5)),
            BOG_LOG | CONSUMED | DEAD_ENDS => Some((3084, 5)),
            EYE | EGGS => Some((21823, 1)),
            _ => None,
        };
        let expected = reward.map(|(item, n)| (item, count(&client, item) + n));
        if id == 3958527 {
            let tools = npc_quest_chain::pickups("quest-quagmire-mining-tools");
            assert_eq!(tools.len(), 10);
            assert!(tools.iter().all(|tool| client.game.npc_model(tool.guid).is_none()));
        }
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        if id == CONSUMED {
            assert_eq!(client.game.npc_model(100_003_100_032), None);
            assert!(!client.game.can_join_group_battle(14105));
        }
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
        if let Some((item, n)) = expected {
            assert_eq!(count(&client, item), n, "quest {id} reward after reconnect");
        }
    }
}

pub(super) fn battle_fixture() -> Fixture {
    let fixture = Fixture::new();
    std::fs::copy(
        content_dir().with_file_name("release").join("job_xp_curve.json"),
        fixture.path().join("job_xp_curve.json"),
    ).unwrap();
    fixture
}

fn check_battles(routes: &[(u32, &[u32])], family: &str) {
    let fixture = battle_fixture();
    add_battles(&fixture);
    if routes == CAVE || routes == SAMPLES {
        fixture.copy_content("quest_nodes.json");
    }
    if routes == DROPS {
        fixture.copy_content("field_kill_rewards.json");
    }
    if routes == FIELD_RUNS {
        add_combat_kits(&fixture);
    }
    for &(id, fights) in routes {
        assert!(shipped().engine.is_enabled(id), "missing battle quest {id}");
        let steps = &shipped().records[&id].objectives;
        assert_eq!(steps.iter().filter(|o| fight_step(o) || (routes == DROPS && o["kind"] == "collect_item")).count(), fights.len());
    }
    check_records(fixture, family, |q| routes.iter().any(|r| r.0 == q.id));
}

impl Client {
    // Only a preceding entry goal may advance on Go, never the kill or clear.
    fn enter_battle(&mut self, quest: &RawQuest, i: usize, selector: u64, credit: u32) -> (CharacterState, Vec<u32>) {
        let (arena, mut expected) = quest_battle::enter_with_progress(
            &mut self.game, &self.at, selector, quest.id, &mut self.now,
        );
        if i > 0 && quest.objectives[i - 1]["kind"] == "enter_fight" {
            assert_eq!(quest.objectives[i - 1]["fight_id"], credit);
            expected[i - 1] = 1;
        }
        assert_eq!(counts(&self.game, quest.id), expected, "quest {}: entering {credit}", quest.id);
        (arena, expected)
    }

    // The bridge and Brawling Ring are fixed field battles, not scripted
    // dungeons. Their last knockout, rather than an exit door, is the win.
    fn finish_field_battle(&mut self, record: &RawQuest, i: usize, battle: u32) {
        let quest = record.id;
        let file = read_json(&content_dir().join("field_battles.json"));
        let row = file["battles"].as_array().unwrap().iter().find(|b| b["id"] == battle).unwrap();
        let starter = &row["spawner"];
        self.at = character_at_for(CHARACTER, 0, serde_json::from_value(starter["position"].clone()).unwrap());
        let (mut arena, mut expected) = self.enter_battle(record, i, starter["guid"].as_u64().unwrap(), battle);
        assert_eq!(row["zone"]["zone_id"], arena.zone_id);
        assert_eq!(npc_quest_chain::active_job(&self.game), 43);
        let pacing = osfr_tools::encounter::pacing::PacingTable::load(&content_dir()).unwrap();
        let pace = pacing.get(battle).unwrap();
        for round in 0..pace.waves.max(1) {
            if round > 0 {
                self.now += pace.wave_gap_ms;
                self.game.tick(&arena, self.now).unwrap();
            }
            for _ in row["enemies"].as_array().unwrap() {
                assert_eq!(counts(&self.game, quest)[i], 0, "quest {quest}: not yet won");
                quest_battle::kill(&mut self.game, &mut arena, &mut self.now);
            }
        }
        let run = self.game.state().encounter.unwrap().active.unwrap();
        assert_eq!(run.encounter_id, battle);
        assert_eq!(run.phase, EncounterPhase::Won);
        expected[i] = 1;
        assert_eq!(counts(&self.game, quest), expected, "quest {quest}: battle {battle}");
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        assert_eq!(counts(&self.game, quest), expected);
        println!("quest {quest}: won field battle {battle}");
    }

    // Helpers must die before their shielded summoner. Count actual knockouts
    // (including multi-target casts), never hits or a summoned helper as its boss.
    fn hunt_field(&mut self, quest: &RawQuest, i: usize, battle: u32, needed: u32) {
        use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
        let id = quest.id;
        let goal = &quest.objectives[i];
        let file = read_json(&content_dir().join("field_battles.json"));
        let row = file["battles"].as_array().unwrap().iter().find(|b| b["id"] == battle).unwrap();
        let starter = &row["spawner"];
        let enemies = row["enemies"].as_array().unwrap();
        let targets: Vec<_> = enemies.iter().filter(|e| {
            goal["model_id"] == e["definition_id"] || goal["in_fight"] == battle ||
                goal["kinds"].as_array().is_some_and(|ks| ks.contains(&e["definition_id"]))
        }).map(|e| e["guid"].as_u64().unwrap()).collect();
        assert!(!targets.is_empty());
        self.at = character_at_for(CHARACTER, 0, serde_json::from_value(starter["position"].clone()).unwrap());
        let mut earned = counts(&self.game, id)[i];
        while earned < needed {
            let before = earned;
            let mut arena = quest_battle::enter(
                &mut self.game, &self.at, starter["guid"].as_u64().unwrap(), id, &mut self.now,
            );
            assert_eq!(row["zone"]["zone_id"], arena.zone_id);
            assert_eq!(npc_quest_chain::active_job(&self.game), quest.job.unwrap_or(43));
            let mut vitals = battle == 12301 && counts(&self.game, id)[i - 1] == 0;
            for _ in 0..500 {
                let run = self.game.state().encounter.unwrap().active.unwrap();
                assert_eq!(run.encounter_id, battle);
                if run.phase == EncounterPhase::Won {
                    break;
                }
                assert_eq!(run.phase, EncounterPhase::Fighting);
                self.now += 700;
                let enemy = run.enemies.iter().filter(|e| e.health > 0 && !e.dormant)
                    .min_by_key(|e| targets.contains(&e.guid));
                if let Some(e) = enemy {
                    arena.position = e.position;
                    arena.position[2] -= 1.5;
                    send(&mut self.game, &arena, &npc_interact(e.guid), self.now);
                    let attack = if vitals {
                        encode_client_request_start_ability(1, 1, Target::Guid(e.guid))
                    } else {
                        npc_select(e.guid, 103)
                    };
                    send(&mut self.game, &arena, &attack, self.now);
                }
                self.game.tick(&arena, self.now).unwrap();
                // A Ninja can counterattack during the tick. Compare all live
                // targets across the whole exchange, including the enemy turn.
                let after = self.game.state().encounter.unwrap().active.unwrap();
                if vitals && enemy.is_some() {
                    assert_eq!(counts(&self.game, id)[i - 1], 1, "Target Vitals on a real Bixie");
                    vitals = false;
                }
                // Lethal Target Vitals unlocks and credits the kill on the same cast.
                let kills = run.enemies.iter().filter(|a| {
                    targets.contains(&a.guid) && !a.dormant && a.health > 0
                        && after.enemies.iter().any(|b| b.guid == a.guid && b.health == 0)
                }).count();
                earned = (earned + kills as u32).min(needed);
                assert_eq!(counts(&self.game, id)[i], earned,
                    "quest {id}: battle {battle}, targets {targets:?}, before {:?}, after {:?}",
                    run.enemies, after.enemies);
            }
            assert_eq!(self.game.state().encounter.unwrap().active.unwrap().phase, EncounterPhase::Won);
            assert!(earned > before, "quest {id}: no new kills from {battle}");
            quest_battle::leave(&mut self.game, &arena, &mut self.now);
            assert_eq!(counts(&self.game, id)[i], earned);
            println!("quest {id}: won {battle} at {earned}/{needed}");
        }
    }

    pub(super) fn fight_waves(&mut self, quest: &RawQuest, i: usize, battle: u32) {
        let id = quest.id;
        if story_lines::ROUTES.iter().any(|r| r.0 == id)
            && !matches!(battle, story_lines::HUNTER | story_lines::THUG)
            && !story_lines::GLOAMED.contains(&battle)
        {
            return self.story_battle(quest, i, battle);
        }
        if story_lines::GLOAMED.contains(&battle) {
            return self.fight_pack(quest, i);
        }
        if world_hunts::ROUTES.iter().chain(story_lines::ROUTES).any(|r| r.0 == id) {
            return self.hunt_world(quest, i, battle);
        }
        let wrong = match id {
            3030032 => Some(14033), // Same Ice Troll definition, outside Howling Hills.
            3090009 => Some(14017), // Brawling Club's brawler
            3957502 => Some(14021), // Hooligan Bullies' archer
            3958504 => Some(14103), // Call of the Wildest's wolf
            3958507 => Some(14074), // Mudshell's marauders and snappers
            _ => None,
        };
        if let Some(other) = wrong {
            self.play_waves(quest, i, other, true);
        }
        self.play_waves(quest, i, battle, false);
    }

    /// The guards shield Geoffrey; only the antidote, not his defeat, opens the way out.
    fn cure_the_queen(&mut self, mut arena: CharacterState, fight: &Fight) {
        let guid = |key: &str| fight.guid(Some(fight.roster.iter().position(|a| a.key == key).unwrap()));
        let (boss, queen) = (guid("boss"), guid("queen"));
        let throne = fight.roster.iter().find(|a| a.key == "queen").unwrap().spot;
        let mut quiet = 0;
        for _ in 0..200 {
            self.now += 700;
            self.game.tick(&arena, self.now).unwrap();
            let run = self.game.state().encounter.unwrap().active.unwrap();
            let live = |e: &&osfr_tools::encounter::EnemyState| e.health > 0 && !e.dormant && e.guid != queen;
            let guards = run.enemies.iter().filter(live).filter(|e| e.guid != boss).count();
            let Some(next) = run.enemies.iter().filter(live).min_by_key(|e| e.guid == boss) else { break };
            // He stands alone for good once no further guards come.
            quiet = if guards > 0 { 0 } else { quiet + 1 };
            if next.guid == boss && quiet < 12 {
                continue;
            }
            quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, next);
        }
        assert_eq!(counts(&self.game, LAST_HOPE), [1, 1, 1, 0, 0, 0], "Geoffrey is down, the Queen still sick");
        arena.position = throne;
        self.now += 1_000;
        send(&mut self.game, &arena, &npc_interact(queen), self.now);
        self.now += 1_000;
        self.game.tick(&arena, self.now).unwrap();
        self.take_exit(&mut arena, fight);
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        assert_eq!(counts(&self.game, LAST_HOPE), [1, 1, 1, 1, 0, 0]);
    }

    fn recover_wand(&mut self, mut arena: CharacterState, door: u64, fight: &Fight) {
        use npc_quest_chain::{pickups, removed, said};
        let id = 3160015;
        let chest = pickups("quest-morgulg-wand-q3160015").remove(0);
        let before = [1, 0, 0, 0];
        for visit in 0..2 {
            arena.position = chest.position;
            self.game.update_npc_visibility(&arena).unwrap();
            self.now += 100;
            let denied = send(&mut self.game, &arena, &npc_interact(chest.guid), self.now);
            assert!(said(&denied, "Great White Snake"));
            assert_eq!(counts(&self.game, id), before);
            self.kill_named(&mut arena, fight, "great_white_snake");
            assert_eq!(counts(&self.game, id), before, "the wand is still in the chest");
            if visit == 0 {
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                arena = quest_battle::enter(&mut self.game, &self.at, door, id, &mut self.now);
            }
        }
        arena.position = chest.position;
        self.game.update_npc_visibility(&arena).unwrap();
        self.game.take_group_credits();
        self.now += 200;
        let opened = send(&mut self.game, &arena, &npc_interact(chest.guid), self.now);
        assert!(removed(&opened, chest.guid));
        assert!(self.game.take_group_credits().is_empty());
        send(&mut self.game, &arena, &npc_interact(chest.guid), self.now + 10);
        assert_eq!(counts(&self.game, id), [1, 1, 0, 0]);
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
    }

    fn rescue_travelers(&mut self, mut arena: CharacterState, door: u64) {
        use npc_quest_chain::{pickups, removed};
        let id = 3110011;
        let travelers = pickups("quest-shadow-travelers-q3110011");
        assert_eq!(travelers.len(), 3);
        let clue = pickups("quest-shadow-clue-q3110011").remove(0);
        self.game.take_group_credits();
        self.now += 100;
        send(&mut self.game, &arena, &npc_interact(clue.guid), self.now);
        assert_eq!(counts(&self.game, id), [1, 0, 0, 0], "too far");
        for (node, expected) in [
            (&travelers[2], [1, 0, 1, 0]), (&clue, [1, 1, 1, 0]),
            (&travelers[0], [1, 1, 2, 0]), (&travelers[1], [1, 1, 3, 0]),
        ] {
            arena.position = node.position;
            self.game.update_npc_visibility(&arena).unwrap();
            self.now += 100;
            let out = send(&mut self.game, &arena, &npc_interact(node.guid), self.now);
            assert!(removed(&out, node.guid));
            assert_eq!(counts(&self.game, id), expected);
            send(&mut self.game, &arena, &npc_interact(node.guid), self.now + 10);
            assert_eq!(counts(&self.game, id), expected, "stale click");
            assert!(self.game.take_group_credits().is_empty());
            if node.guid == travelers[2].guid {
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                arena = quest_battle::enter(&mut self.game, &self.at, door, id, &mut self.now);
                self.game.take_group_credits(); // Drain the fresh battle entry, not the next pickup.
                arena.position = node.position;
                self.game.update_npc_visibility(&arena).unwrap();
                assert!(!self.game.npc_table().unwrap().visible().contains(&node.guid));
            }
        }
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
    }

    fn treat_hive_patients(&mut self, mut arena: CharacterState) {
        use npc_quest_chain::{pickups, removed};
        use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
        let cast = encode_client_request_start_ability(1, 3, Target::Guid(arena.guid));
        let id = 3090002;
        let patients = pickups("quest-injured-bixie-q3090002");
        let mut bodies = BTreeSet::new();
        self.now += 100;
        send(&mut self.game, &arena, &cast, self.now);
        assert_eq!(counts(&self.game, id), [0, 0], "First Aid at entry");
        for (index, patient) in patients.iter().enumerate() {
            assert!(patient.presentation.prone);
            bodies.insert((patient.model_id, patient.presentation.name_id.unwrap()));
            arena.position = patient.position;
            self.game.update_npc_visibility(&arena).unwrap();
            self.now += 100;
            let hint = send(&mut self.game, &arena, &npc_interact(patient.guid), self.now);
            assert!(hint.replies.iter().any(|p| p.starts_with(&[103, 0])
                && p[2..6] == 387198_i32.to_le_bytes() && p[10..14] == 1_i32.to_le_bytes()));
            send(&mut self.game, &arena, &cast, self.now + 1);
            assert_eq!(counts(&self.game, id), [index as u32, 0], "click or cooldown");
            self.now += 15_000;
            let treated = send(&mut self.game, &arena, &cast, self.now);
            assert!(removed(&treated, patient.guid), "patient {index}");
            assert_eq!(counts(&self.game, id), [index as u32 + 1, 0]);
        }
        assert_eq!(bodies, BTreeSet::from([(211, 17051), (220, 17052), (218, 17053)]));
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        assert_eq!(counts(&self.game, id), [10, 0], "no Queen or worker objective required");
    }

    fn rescue_yaren(&mut self, mut arena: CharacterState, door: u64) {
        use npc_quest_chain::{added, pickups, removed};
        use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
        let ice = pickups("quest-yaren-ice-q3160012").remove(0);
        let yaren = pickups("quest-yaren-rescued-q3160012").remove(0);
        let id = 3160012;
        let cast = |guid| encode_client_request_start_ability(1, 3, Target::Guid(guid));
        let launch = cast(arena.guid);
        let before = [1, 0, 0, 0, 0];
        self.now += 1000;
        send(&mut self.game, &arena, &cast(ice.guid), self.now);
        assert_eq!(counts(&self.game, id), before, "remote cast");
        arena.position = ice.position;
        self.game.update_npc_visibility(&arena).unwrap();
        for action in [npc_interact(ice.guid), npc_interact(yaren.guid), cast(yaren.guid)] {
            self.now += 100;
            send(&mut self.game, &arena, &action, self.now);
            assert_eq!(counts(&self.game, id), before, "click or stale target");
        }
        self.now += 100;
        let thawed = send(&mut self.game, &arena, &launch, self.now);
        assert_eq!(counts(&self.game, id), [1, 1, 0, 0, 0], "do not auto-talk");
        assert!(removed(&thawed, ice.guid));
        assert!(added(&thawed, yaren.guid));
        self.now += 500;
        send(&mut self.game, &arena, &cast(ice.guid), self.now);
        assert_eq!(counts(&self.game, id), [1, 1, 0, 0, 0]);
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        arena = quest_battle::enter(&mut self.game, &self.at, door, id, &mut self.now);
        arena.position = yaren.position;
        self.game.update_npc_visibility(&arena).unwrap();
        self.now += 500;
        let talk = send(&mut self.game, &arena, &npc_interact(yaren.guid), self.now);
        assert!(removed(&talk, yaren.guid));
        assert_eq!(counts(&self.game, id), [1, 1, 1, 0, 0]);
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
    }

    fn escort_acade(&mut self, mut arena: CharacterState, door: u64) {
        use npc_quest_chain::{added, objective_update, pickups, quest_abandon, removed, said};
        const ACADE: u64 = 9_500_000_546;
        assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, 0, 0], "met Acade on the beach");
        let nests = pickups("quest-cray-eggs-q3090030");
        assert_eq!(nests.len(), 5);
        {
            let mut abandoned = self.game.clone();
            let drop = send(&mut abandoned, &arena, &quest_abandon(RISKY_RESEARCH), self.now);
            assert!(removed(&drop, ACADE));
            assert!(!added(&abandoned.tick(&arena, self.now + 250).unwrap(), ACADE));
        }
        let down = self.game.receive_arena_damage(u32::MAX, self.now).unwrap();
        assert!(removed(&down, ACADE));
        assert!(down.replies.iter().any(|p| p.starts_with(&[41, 0, 125, 0])));
        self.now += 250;
        assert!(!added(&self.game.tick(&arena, self.now).unwrap(), ACADE));
        // The free 41/122 stands the Medic up in place; the next tick redraws Acade.
        self.now += 100;
        let up = send(&mut self.game, &arena, &[41, 0, 122, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], self.now);
        assert!(up.zoning.is_none());
        assert!(up.replies.iter().any(|p| p.starts_with(&[41, 0, 126, 0])));
        self.now += 250;
        let revived = self.game.tick(&arena, self.now).unwrap();
        let acade = revived.replies.iter().filter_map(|p| osfr_tools::startup_world::parse_add_npc(p).ok())
            .find(|s| s.actor_id == ACADE).expect("Acade returns after the Medic stands up");
        assert_eq!((acade.model_id, acade.name_string_id), (771, 74851));
        assert_eq!(acade.position[..3], arena.position);

        // Isolate the escort from combat balance; still defeat each real guard via its menu.
        self.game.set_dev_tools(true);
        self.game.set_role(osfr_tools::account_store::AccountRole::Admin);
        send(&mut self.game, &arena, &osfr_tools::chat::local_request("realm god"), self.now);
        let distance = |a: [f32; 3], b: [f32; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        for (index, nest) in nests.iter().enumerate() {
            let click = npc_interact(nest.guid);
            if index == 0 {
                let mut ahead = arena.clone();
                ahead.position = nest.position;
                let solo = send(&mut self.game, &ahead, &click, self.now);
                assert!(said(&solo, "closer"));
                assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, 0, 0]);
            }
            let start = arena.position;
            let steps = (distance(start, nest.position) / 1.3).ceil() as u32;
            let mut followed = false;
            for n in 1..=steps {
                arena.position = std::array::from_fn(|i| {
                    start[i] + (nest.position[i] - start[i]) * (n as f32 / steps as f32)
                });
                self.now += 250;
                self.game.on_location(&arena, self.now).unwrap();
                let step = self.game.tick(&arena, self.now).unwrap();
                followed |= step.replies.iter().any(|p| p.starts_with(&[125, 0]) && p[2..10] == ACADE.to_le_bytes());
            }
            assert!(followed, "Acade did not follow the Medic to nest {index}");
            self.game.update_npc_visibility(&arena).unwrap();
            let guarded = send(&mut self.game, &arena, &click, self.now);
            assert!(said(&guarded, "nearby crays"), "nest {index}");
            assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, index as u32, 0]);

            let run = self.game.state().encounter.unwrap().active.unwrap();
            let mut fighter = arena.clone();
            for guard in run.enemies.iter().filter(|e| {
                e.health > 0 && !e.dormant && distance(e.position, nest.position) <= 15.
            }) {
                quest_battle::kill_target(&mut self.game, &mut fighter, &mut self.now, guard);
            }
            self.game.take_group_credits();
            self.now += 100;
            let picked = send(&mut self.game, &arena, &click, self.now);
            let count = index as u32 + 1;
            assert!(removed(&picked, nest.guid));
            assert!(objective_update(&picked, RISKY_RESEARCH, 2, count));
            assert!(picked.replies.iter().any(|p| p.starts_with(&[35, 0, 8, 0])
                && p[4..12] == ACADE.to_le_bytes() && p[12..16] == 3_900_000i32.to_le_bytes()));
            assert_eq!(picked.replies.iter().any(|p| p.starts_with(&[103, 0])
                && p[2..6] == 75974i32.to_le_bytes()), count == 5);
            assert!(self.game.take_group_credits().is_empty());
            self.now += 1_500;
            assert_eq!(removed(&self.game.tick(&arena, self.now).unwrap(), ACADE), count == 5);
            let stale = send(&mut self.game, &arena, &click, self.now);
            assert!(!stale.changed, "nest {index} was already sampled");
            assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, count, 0]);
            if count == 1 {
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                arena = quest_battle::enter(&mut self.game, &self.at, door, RISKY_RESEARCH, &mut self.now);
                assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, 1, 0]);
            }
        }
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        assert_eq!(counts(&self.game, RISKY_RESEARCH), [1, 5, 0], "ready to return to Doctor Callahan");
    }

    fn kill_named(&mut self, arena: &mut CharacterState, fight: &Fight, key: &str) -> Outcome {
        let slot = fight.roster.iter().position(|a| a.key == key).unwrap();
        let run = self.game.state().encounter.unwrap().active.unwrap();
        let enemy = run.enemies.iter().find(|e| e.guid == fight.guid(Some(slot)) && !e.dormant).unwrap();
        quest_battle::kill_target(&mut self.game, arena, &mut self.now, enemy)
    }

    fn play_waves(&mut self, quest: &RawQuest, i: usize, battle: u32, wrong_room: bool) {
        let id = quest.id;
        let goal = &quest.objectives[i];
        let quake = goal["kind"] == "use_ability";
        let drop = goal["kind"] == "collect_item";
        let pickup = goal["kind"] == "collect_node";
        let rescue = goal["kind"] == "interact_actor";
        let visit = goal["kind"] == "visit_position";
        let clear = !pickup && !drop && !quake && !rescue && !visit && goal["kind"] != "defeat";
        let needed = if clear || visit { 1 } else if drop || pickup { goal["quantity"].as_u64().unwrap() as u32 }
            else { goal["count"].as_u64().unwrap() as u32 };
        if matches!(battle, 96 | 12301 | 12302) {
            return self.hunt_field(quest, i, battle, needed);
        }
        if matches!(battle, 12303 | 12340 | 12400) {
            assert_eq!(goal["encounter_id"], battle);
            return self.finish_field_battle(quest, i, battle);
        }
        let door = DOORS.entrances.iter().find(|d| d.fight == Some(battle)).unwrap();
        let scene = DOORS.scene(door.scene.as_deref().unwrap()).unwrap();
        let fight = FIGHTS.iter().find(|f| f.id == battle).unwrap();
        let credit = door.counts_as.unwrap_or(battle);
        if clear {
            assert!(goal["encounter_id"] == credit || goal["alternatives"].as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["encounter_id"] == credit)),
                "quest {id}: {} does not award this clear", door.title);
        }
        if let Some(required) = goal.get("in_fight") {
            assert_eq!(*required != credit, wrong_room, "quest {id} in {}", door.title);
        }
        let any_enemy = goal["in_fight"] == credit && goal.get("model_id").is_none() && goal.get("kinds").is_none();
        let targets: BTreeSet<_> = fight.roster.iter().enumerate().filter_map(|(slot, actor)| {
            let matches = goal["model_id"] == actor.definition_id || goal["target_actor_kind_id"] == actor.definition_id || goal["kinds"].as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| *k == actor.definition_id));
            (any_enemy || matches || drop_kinds(id).contains(&actor.definition_id))
                .then(|| fight.guid(Some(slot)))
        }).collect();
        assert!(clear || pickup || rescue || visit || !targets.is_empty(), "quest {id}: no target in {battle}");
        if id == HEWEYS_ESCAPE {
            // The outdoor actors are already visible. Neither can skip the rescue.
            for npc in [9_000_000_102, 9_000_000_402] {
                let (at, actor) = shipped().giver(CHARACTER, npc).unwrap();
                self.now += 10;
                npc_quest_chain::talk(&mut self.game, &at, actor, self.now);
                assert_eq!(counts(&self.game, id), [1, 0, 0, 0]);
                assert_eq!(npc_quest_chain::pending_turnin(&self.game), None);
            }
        }
        self.at = character_at_for(CHARACTER, 0, door.at);
        let mut earned = counts(&self.game, id)[i];
        let mut wins = 0;
        if id == CONSUMED {
            assert_eq!(self.game.npc_model(9_500_002_004), None);
            assert_eq!(self.game.npc_model(door.guid), Some(404));
            assert!(self.game.can_join_group_battle(battle));
        }
        if id == 3030038 {
            assert_eq!(self.game.npc_model(door.guid), Some(398));
            assert_eq!(counts(&self.game, id), [1, 0, 0]);
            assert!(self.game.can_join_group_battle(battle));
        }
        if id == 3010027 {
            // A failed hunt keeps the kills, not credit for the boss or the report.
            let (mut arena, _) = self.enter_battle(quest, i, door.guid, credit);
            self.now += 2000;
            self.game.tick(&arena, self.now).unwrap();
            let run = self.game.state().encounter.unwrap().active.unwrap();
            // The Archer's volley can hit the whole opening pack. Leave before wave two.
            let pack = run.enemies.iter().filter(|e| !e.dormant && targets.contains(&e.guid));
            assert_eq!(pack.clone().count(), 3);
            for enemy in pack {
                let active = self.game.state().encounter.unwrap().active.unwrap();
                if active.enemies.iter().any(|e| e.guid == enemy.guid && e.health > 0) {
                    quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, enemy);
                }
            }
            quest_battle::leave(&mut self.game, &arena, &mut self.now);
            assert_eq!(counts(&self.game, id), [1, 1, 3, 0]);
            earned = 3;
        }
        while earned < needed {
            let before = earned;
            let (mut arena, expected) = self.enter_battle(quest, i, door.guid, credit);
            assert_eq!(arena.zone_id, scene.zone_id, "quest {id}: {}", door.title);
            if id == 3090002 {
                return self.treat_hive_patients(arena);
            }
            if id == 3160015 {
                return self.recover_wand(arena, door.guid, fight);
            }
            if id == 3110011 {
                return self.rescue_travelers(arena, door.guid);
            }
            if id == 3160012 {
                return self.rescue_yaren(arena, door.guid);
            }
            if id == 3090015 && expected[i - 1] == 0 {
                use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
                assert_eq!(expected, [1, 0, 0, 0]);
                let vitamins = encode_client_request_start_ability(1, 1, Target::Guid(arena.guid));
                self.now += 700;
                send(&mut self.game, &arena, &vitamins, self.now);
                assert_eq!(counts(&self.game, id), [1, 1, 0, 0], "Vitamins must not defeat a Hooligan");
            }
            assert_eq!(npc_quest_chain::active_job(&self.game), quest.job.unwrap_or(43), "quest {id}");
            if id == 3160033 {
                let site = npc_quest_chain::pickups("quest-sven-q3160033").remove(0);
                arena.position = site.position;
                self.now += 100;
                self.game.on_location(&arena, self.now).unwrap();
                self.game.update_npc_visibility(&arena).unwrap();
                assert_eq!(counts(&self.game, id), [1, 0, 0, 0]);
                let early = send(&mut self.game, &arena, &npc_interact(site.guid), self.now + 1);
                assert!(!npc_quest_chain::removed(&early, site.guid));
                assert_eq!(counts(&self.game, id), [1, 0, 0, 0]);
            }
            if visit {
                assert_eq!(arena.zone_id, goal["zone_id"].as_u64().unwrap() as u32);
                arena.position = serde_json::from_value(goal["position"].clone()).unwrap();
                self.now += 500;
                self.game.on_location(&arena, self.now).unwrap();
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id)[i], 1, "quest {id} checkpoint {i}");
                return;
            }
            if id == VILLAGERS {
                return self.free_villagers(arena, fight);
            }
            if battle == 13050 && !pickup && id != 3958562 {
                self.capture_the_towers(&mut arena, fight);
                earned += 1;
                assert_eq!(counts(&self.game, id)[i], earned, "Brutus counts before the exit");
                self.take_exit(&mut arena, fight);
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id)[i], earned);
                continue;
            }
            if rescue {
                let slot = |key: &str| fight.roster.iter().position(|a| a.key == key).unwrap();
                for key in ["bonfire", "bucket", "hoard_2", "hoard_1", "bonfire_ready", "bonfire_ready"] {
                    let guid = fight.guid(Some(slot(key)));
                    if key.starts_with("hoard_") {
                        let run = self.game.state().encounter.unwrap().active.unwrap();
                        let guard = run.enemies.iter().find(|e| e.guid == guid).unwrap();
                        quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, guard);
                    } else {
                        arena.position = fight.roster[slot(key)].spot;
                        self.now += 500;
                        send(&mut self.game, &arena, &npc_interact(guid), self.now);
                    }
                    assert_eq!(counts(&self.game, id)[i], u32::from(key == "bonfire_ready"), "rescue at {key}");
                }
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id), [1, 0]);
                return;
            }
            if battle == 14029 && matches!(id, 3090014 | 3958100 | 3958491 | 3958565) {
                let slot = fight.roster.iter().position(|a| a.key == "lower_1").unwrap();
                let run = self.game.state().encounter.unwrap().active.unwrap();
                let bear = run.enemies.iter().find(|e| e.guid == fight.guid(Some(slot))).unwrap();
                quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, bear);
                assert_eq!(counts(&self.game, id)[i], earned, "ordinary bears are neither rebels nor Big Hungry");
            }
            if id == 3958562 {
                // One shaman per instance. The patrol need not reach Brutus to keep the kill.
                let run = self.game.state().encounter.unwrap().active.unwrap();
                let shaman = run.enemies.iter().find(|e| targets.contains(&e.guid)).unwrap();
                quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, shaman);
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                earned += 1;
                assert_eq!(counts(&self.game, id)[i], earned);
                continue;
            }
            if id == LAST_HOPE {
                return self.cure_the_queen(arena, fight);
            }
            if id == RISKY_RESEARCH {
                return self.escort_acade(arena, door.guid);
            }
            if id == 3958605 {
                let stash = npc_quest_chain::pickups("quest-kluggenkrush-stash").remove(0);
                let click = npc_interact(stash.guid);
                arena.position = stash.position;
                self.game.update_npc_visibility(&arena).unwrap();
                send(&mut self.game, &arena, &click, self.now);
                assert_eq!(counts(&self.game, id), [0, 0, 0]);
                let slot = |key: &str| fight.roster.iter().position(|a| a.key == key).unwrap();
                for key in ["commander", "soldier_1", "soldier_2", "soldier_3", "soldier_4",
                    "soldier_5", "soldier_6", "archer_1", "return_commander", "chef", "boar_1",
                    "boar_2", "boar_3", "boar_4", "boar_5", "boar_6", "return_chef", "brix", "boss"] {
                    let index = slot(key);
                    arena.position = fight.roster[index].spot;
                    self.now += 500;
                    let guid = fight.guid(Some(index));
                    let line = match key {
                        "commander" => Some(91717),
                        "return_commander" => Some(91719),
                        "chef" => Some(91721),
                        "return_chef" => Some(91723),
                        _ => None,
                    };
                    if let Some(text) = line {
                        use osfr_tools::npc_interaction::{GOODBYE_CHOICE_RESPONSE, dialogue_choice_row, encode_dialogue_close_26_4};
                        let click = npc_interact(guid);
                        let opened = send(&mut self.game, &arena, &click, self.now);
                        let dialog = opened.replies.iter().find(|p| p.starts_with(&[26, 0, 3, 0])).unwrap();
                        assert_eq!(&dialog[12..20], &guid.to_le_bytes(), "{key} camera");
                        let decoded = decode_dialogue_26_3(dialog).unwrap();
                        assert_eq!(decoded.initial_dwords[0], text);
                        assert_eq!(decoded.choices, [dialogue_choice_row(GOODBYE_CHOICE_RESPONSE, 4826)]);
                        let exit = dialogue_choice(GOODBYE_CHOICE_RESPONSE);
                        let closed = send(&mut self.game, &arena, &exit, self.now + 10);
                        assert!(closed.replies.contains(&encode_dialogue_close_26_4()), "{key} Exit");
                        let again = send(&mut self.game, &arena, &click, self.now + 20);
                        assert!(!again.replies.iter().any(|p| p.starts_with(&[26, 0, 3, 0])));
                        self.now += 4500;
                        self.game.tick(&arena, self.now).unwrap();
                    } else {
                        if matches!(key, "brix" | "boss") { self.game.tick(&arena, self.now).unwrap(); }
                        let run = self.game.state().encounter.unwrap().active.unwrap();
                        let enemy = run.enemies.iter().find(|e| e.guid == guid && !e.dormant)
                            .unwrap_or_else(|| panic!("{key} not released"));
                        quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, enemy);
                    }
                }
                assert_eq!(counts(&self.game, id), [1, 0, 0], "victory is not the shard");
                arena.position = stash.position;
                self.game.update_npc_visibility(&arena).unwrap();
                self.now += 500;
                let pickup = send(&mut self.game, &arena, &click, self.now);
                assert!(npc_quest_chain::removed(&pickup, stash.guid));
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id), [1, 1, 0]);
                return;
            }
            if id == 3958629 {
                self.kill_named(&mut arena, fight, "bandit_1");
                assert_eq!(counts(&self.game, id), [0, 0], "a bonus Bandit is not Jake");
                let hit = self.kill_named(&mut arena, fight, "boss");
                assert!(npc_quest_chain::added(&hit, fight.guid(None)));
                assert_eq!(counts(&self.game, id), [1, 0], "Jake counts before the exit");
                self.take_exit(&mut arena, fight);
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id), [1, 0]);
                return;
            }
            if battle == 13076 {
                // Garros unseals the queen. Neither a knockout nor an open
                // door substitutes for using the exit or the personal site.
                let guid = |key: &str| fight.guid(Some(fight.roster.iter().position(|s| s.key == key).unwrap()));
                let queen = guid("venoxa");
                for key in ["garros", "venoxa"] {
                    let run = self.game.state().encounter.unwrap().active.unwrap();
                    assert_eq!(run.enemies.iter().find(|e| e.guid == queen).unwrap().dormant, key == "garros");
                    if pickup && key == "venoxa" {
                        let site = npc_quest_chain::pickups(goal["node_type"].as_str().unwrap()).remove(0);
                        arena.position = site.position;
                        self.game.update_npc_visibility(&arena).unwrap();
                        self.now += 100;
                        let early = send(&mut self.game, &arena, &npc_interact(site.guid), self.now);
                        assert!(!npc_quest_chain::removed(&early, site.guid));
                        assert!(npc_quest_chain::said(&early, "Venoxa"));
                        assert_eq!(counts(&self.game, id), expected, "Garros alone cannot unlock the site");
                    }
                    let target = guid(key);
                    let enemy = run.enemies.iter().find(|e| e.guid == target).unwrap();
                    let hit = quest_battle::kill_target(&mut self.game, &mut arena, &mut self.now, enemy);
                    assert_eq!(npc_quest_chain::added(&hit, fight.guid(None)), key == "venoxa");
                    assert_eq!(counts(&self.game, id), expected, "quest {id}: after {key}");
                }
                if clear {
                    self.take_exit(&mut arena, fight);
                    assert_eq!(counts(&self.game, id), [1, 0], "rescue credited at the exit");
                    quest_battle::leave(&mut self.game, &arena, &mut self.now);
                    assert_eq!(counts(&self.game, id), [1, 0]);
                    return;
                }
            }
            if pickup && id != CRYSTALS {
                use npc_quest_chain::{pickups, removed};
                let (zone, model, name, total) = match id {
                    3010013 => (1238, 84, 103430, 6),
                    3010032 => (1215, 3082, 103450, 6),
                    3010014 => (1226, 322, 103436, 1),
                    EYE => (1214, 155, 71184, 1),
                    EGGS => (1214, 54, 71155, 10),
                    THEORY => (1214, 544, 71171, 1),
                    3090012 => (1208, 80, 130637, 6),
                    3090031 => (1231, 928, 130693, 7),
                    3957859 => (1235, 54, 384093, 5),
                    3957980 => (1206, 68, 14801, 3),
                    3090020 => (1221, 931, 130638, 6),
                    3090025 => (1234, 84, 130672, 5),
                    3150024 => (1214, 3832, 95007, 1),
                    3958566 => (1230, 584, 74336, 1),
                    3958539 => (1231, 513, 4213, 1),
                    3950218 => (1216, 468, 2291, 1),
                    3958027 => (1216, 349, 93978, 1),
                    3958550 => (1233, 253, 23119, 1),
                    3958551 => (1233, 52, 390655, 1),
                    3958560 => (1220, 8, 18071, 1),
                    3958561 => (1220, 693, 390450, 4),
                    3090032 if i == 1 => (1224, 65, 130695, 4),
                    3090032 => (1224, 84, 130697, 4),
                    3090024 => (1236, 65, [130646, 130648, 130667, 130650, 130651, 130653, 130655][i], 1),
                    3958590 => (1236, 584, 22393, 7),
                    3958591 => (1236, 132, 72015, 1),
                    3958570 => (1222, 683, 91611, 6),
                    3958571 => (1222, 928, 91607, 8),
                    3958600 => (1227, 691, 386280, 10),
                    3958624 => (256671, 1633, 408873, 1),
                    3958625 => (256671, 1628, 408872, 1),
                    3958632 => (256671, 1631, 440144, 4),
                    3958652 => (256671, 156, 408946, 2),
                    MAC_ARTIFACT | TOMMY_RESEARCH => (209974, 1678, 408914, 1),
                    3958649 => (209974, 1639, 407539, 1),
                    _ => (1230, 541, 10468, 1),
                };
                let node_type = goal["node_type"].as_str().unwrap();
                let sites = pickups(node_type);
                assert_eq!(sites.len(), total);
                let personal = matches!(id, 3010013 | 3010014 | 3010032 | 3957859 | 3957980 | 3090020 | 3090025 | 3150024
                    | 3958632 | 3958652 | MAC_ARTIFACT | TOMMY_RESEARCH);
                if personal {
                    let credit = osfr_tools::quest_engine::QuestEvent::CollectNode { node_type: node_type.to_owned() };
                    assert!(!self.game.receive_group_credit(credit, None).unwrap().changed);
                    assert_eq!(counts(&self.game, id), expected);
                    self.game.take_group_credits();
                }
                for (index, node) in sites.iter().enumerate() {
                    if id == 3957980 && index == 2 {
                        // kKwh4J_HLZU 338–344: Umari drops at 2/3. The last cube
                        // can be collected while the upper exit is open.
                        self.kill_named(&mut arena, fight, "boss");
                        self.now += 500;
                        self.game.tick(&arena, self.now).unwrap();
                        assert_eq!(counts(&self.game, id), [2, 0]);
                        let shared = self.game.take_group_credits();
                        assert!(shared.iter().any(|event| matches!(event,
                            osfr_tools::quest_engine::QuestEvent::Kill { fact } if fact.fight == Some(14013))));
                        assert!(!shared.iter().any(|event| matches!(event,
                            osfr_tools::quest_engine::QuestEvent::CollectNode { .. })));
                    }
                    assert_eq!((node.zone_id, node.model_id, node.presentation.name_id), (zone, model, Some(name)));
                    arena.position = node.position;
                    arena.position[0] += 1.5;
                    let request = npc_interact(node.guid);
                    let mut outside = arena.clone();
                    outside.zone_id = 0;
                    self.now += 100;
                    assert!(!send(&mut self.game, &outside, &request, self.now).changed);
                    self.game.update_npc_visibility(&arena).unwrap();
                    let picked = send(&mut self.game, &arena, &request, self.now + 1);
                    if id == 3958560 {
                        assert!(picked.replies.contains(&osfr_tools::chat::string_say(node.guid, 18073)));
                    }
                    assert!(removed(&picked, node.guid), "quest {id}, site {index}");
                    if personal {
                        assert!(self.game.take_group_credits().is_empty());
                        if index == 0 && total > 1 {
                            // (R) Even past the one-second cooldown, visit another site.
                            self.now += 1_100;
                            let tick = self.game.tick(&arena, self.now).unwrap();
                            assert!(!npc_quest_chain::added(&tick, node.guid));
                        }
                    }
                    assert!(!send(&mut self.game, &arena, &request, self.now + 2).changed);
                    assert_eq!(counts(&self.game, id)[i], index as u32 + 1);
                }
                assert_eq!(self.game.state().encounter.unwrap().active.unwrap().phase, EncounterPhase::Fighting);
                if id == 3957980 {
                    self.take_exit(&mut arena, fight);
                }
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id)[i], needed, "quest {id}: kept sample after leaving");
                return;
            }
            if battle == 14007 {
                self.clear_cave(&mut arena, fight, id);
                quest_battle::leave(&mut self.game, &arena, &mut self.now);
                assert_eq!(counts(&self.game, id)[i], needed, "quest {id}: after cave return");
                return;
            }
            if battle == 14041 {
                // Approach Hildegarde before the first descent. Her challenge opens
                // the camp; going directly to the Bruisers skips that trigger.
                arena.position = fight.points["intro"][0];
                for _ in 0..15 {
                    self.now += 1000;
                    self.game.tick(&arena, self.now).unwrap();
                }
                assert_eq!(counts(&self.game, id), expected, "the host is not a kill");
            }
            if battle == 14016 {
                self.reunite_cubs(&mut arena, fight);
                assert_eq!(counts(&self.game, id), expected, "cub rescues aren't defeats");
            }
            if id == 3110023 {
                let medicine = npc_quest_chain::pickups("quest-patterwings-medicine-q3110023").remove(0);
                let collect = |c: &mut Client, arena: &mut CharacterState| {
                    arena.position = medicine.position;
                    c.game.update_npc_visibility(arena).unwrap();
                    c.game.take_group_credits();
                    c.now += 500;
                    let click = npc_interact(medicine.guid);
                    let picked = send(&mut c.game, arena, &click, c.now);
                    assert!(npc_quest_chain::removed(&picked, medicine.guid));
                    assert!(c.game.take_group_credits().is_empty());
                    assert!(!send(&mut c.game, arena, &click, c.now + 1).changed);
                };
                // Compare both supported orders starting from the identical live instance.
                let mut late = Client::new(self.game.clone(), self.at.clone());
                late.now = self.now;
                let mut scene = arena.clone();
                late.kill_named(&mut scene, fight, "boss");
                late.now += 500;
                late.game.tick(&scene, late.now).unwrap();
                assert_eq!(counts(&late.game, id), [1, 0, 0]);
                collect(&mut late, &mut scene);
                assert_eq!(counts(&late.game, id), [1, 1, 0]);
                collect(self, &mut arena);
                assert_eq!(counts(&self.game, id), [0, 1, 0]);
            }
            // When the fighting pauses, follow the miner to the cave-in rather than
            // waiting forever where the last Robgoblin fell.
            let mut escort = fight.roster.iter().enumerate().find(|(_, a)| a.key == "miner")
                .map(|(i, a)| (fight.guid(Some(i)), a.spot));
            let mut briar_path = ["vortex", "bridge"].into_iter();
            let mut opened = false;
            let mut qualifying = 0;
            let mut target = None;
            let chest = (battle == 14091).then(|| fight.roster.iter().position(|a| a.key == "treasure").unwrap());
            // Pixie Hunters ends by releasing four dancers, not killing Macannis.
            let macannis = (battle == 14085).then(|| {
                fight.guid(Some(fight.roster.iter().position(|a| a.key == "boss").unwrap()))
            });
            let mut dancers = fight.roster.iter().enumerate()
                .filter(|(_, actor)| actor.tags.iter().any(|tag| tag == "fairy"));
            if quake {
                use osfr_tools::item_bar::use_wire::{Target, encode_client_request_start_ability};
                // A full bar per visit. The area hit still earns one use,
                // not one per nearby body. Basic attacks below earn none.
                let run = self.game.state().encounter.unwrap().active.unwrap();
                let e = run.enemies.iter().find(|e| targets.contains(&e.guid) && !e.dormant).unwrap();
                arena.position = e.position;
                self.now += 700;
                let cast = encode_client_request_start_ability(1, 1, Target::Guid(e.guid));
                send(&mut self.game, &arena, &cast, self.now);
                earned += 1;
                assert_eq!(counts(&self.game, id)[i], earned, "Quake on Marauder {}", e.guid);
            }
            for _ in 0..900 {
                let run = self.game.state().encounter.unwrap().active.unwrap();
                assert_eq!(run.encounter_id, battle);
                assert_eq!(run.phase, EncounterPhase::Fighting,
                    "quest {id}, battle {battle} at {:?}, target {target:?}", counts(&self.game, id));
                self.now += 700;
                let mut shot = None;
                // An open route can reach the boss before the required hunt or drop targets.
                // Clear guards before their protected leader even when the leader is the target.
                let live = run.enemies.iter().filter(|e| e.health > 0 && !e.dormant && Some(e.guid) != macannis);
                // Wait out Hildegarde's room handoffs rather than attacking her speaker.
                let speaking = battle == 14041 && live.clone().any(|e| {
                    fight.roster.iter().enumerate().any(|(slot, actor)| {
                        actor.kind == "speaker" && fight.guid(Some(slot)) == e.guid
                    })
                });
                // Summoned help does not shield anybody; it may come for as long as the leader stands.
                let guards = |tag: &str| run.enemies.iter().any(|e| e.health > 0
                    && fight.roster.iter().enumerate().any(|(i, a)| {
                        fight.guid(Some(i)) == e.guid && a.tags.iter().any(|t| t == tag)
                    }));
                let next = live.filter(|_| !speaking).min_by_key(|e| {
                    // Clear both of Verda's Seerdoctors and the Stranger's Greater
                    // Hound before their leaders. Roster order is alphabetical.
                    let protected = fight.roster.iter().enumerate().any(|(i, a)| {
                        (a.guarded_by.as_deref().is_some_and(guards)
                            || fight.actors.get(&a.key).and_then(|row| row.protection.as_ref())
                                .is_some_and(|p| guards(&p.tag))
                            || a.boss && matches!(battle, 13052 | 14008 | 14037 | 14083))
                            && fight.guid(Some(i)) == e.guid
                    });
                    let priority = if matches!(battle, 14008 | 14003 | 14037) {
                        // Advance pack by pack, not between distant bounty targets.
                        arena.position.iter().zip(e.position)
                            .map(|(a, b)| (a - b).powi(2)).sum::<f32>() as u32
                    } else {
                        u32::from(earned < needed && !targets.contains(&e.guid))
                    };
                    (protected, priority)
                });
                if let Some(e) = next {
                    arena.position = e.position;
                    if target != Some(e.guid) {
                        send(&mut self.game, &arena, &npc_interact(e.guid), self.now);
                        target = Some(e.guid);
                    }
                    let hit = send(&mut self.game, &arena, &npc_select(e.guid, 103), self.now);
                    if drop && enemy_hp(&hit.replies, e.guid) == Some(0) {
                        if targets.contains(&e.guid) {
                            qualifying += 1;
                            let max = (earned + 1).min(needed);
                            if !wrong_room {
                                if id == 3957502 {
                                    assert_eq!(counts(&self.game, id)[i], earned, "mail must be picked up");
                                    if let Some(pile) = hit.replies.iter()
                                        .filter_map(|p| osfr_tools::startup_world::parse_add_npc(p).ok())
                                        .find(|s| s.name_string_id == 46_768 && s.model_id == 27)
                                    {
                                        let click = npc_interact(pile.actor_id);
                                        self.now += 10;
                                        send(&mut self.game, &arena, &click, self.now);
                                        send(&mut self.game, &arena, &click, self.now + 1);
                                        earned = max;
                                    }
                                } else if !matches!(id, 3957507 | 3958507) {
                                    let next = counts(&self.game, id)[i];
                                    assert!((earned..=max).contains(&next), "quest {id}: invalid drop credit {next}");
                                    earned = next;
                                } else {
                                    earned = max;
                                }
                            }
                        }
                        assert_eq!(counts(&self.game, id)[i], earned, "quest {id}, battle {battle}, hit {}", e.guid);
                    }
                    shot = Some(hit);
                } else if macannis.is_some() && qualifying as usize == targets.len() {
                    // A quiet gap between rings is not the end of the fourth wave.
                    if let Some((slot, dancer)) = dancers.next() {
                        arena.position = dancer.spot;
                        let click = npc_interact(fight.guid(Some(slot)));
                        shot = Some(send(&mut self.game, &arena, &click, self.now));
                    }
                } else if let Some(slot) = chest { // answered with a line while a wave is still to come
                    arena.position = fight.roster[slot].spot;
                    shot = Some(send(&mut self.game, &arena, &npc_interact(fight.guid(Some(slot))), self.now));
                } else if let Some((_, pos)) = escort {
                    arena.position = pos;
                } else if let Some(point) = match battle {
                    14018 => Some("tomb"),
                    14075 => briar_path.next(),
                    14027 => Some("child"),
                    14042 => Some("clearing"),
                    14047 => Some("shrine"),
                    14029 => Some("summit"),
                    14043 => Some("practice"),
                    14096 => Some("yeti_spot"),
                    13003 => Some("speaker"),
                    _ => None,
                } {
                    arena.position = fight.points[point][0];
                }
                let tick = self.game.tick(&arena, self.now).unwrap();
                if goal["kind"] == "defeat" {
                    // A Warrior's Counterattack can finish a different Cultist during
                    // the enemy turn. Count each live target once across both packets.
                    let deaths = run.enemies.iter().filter(|enemy| {
                        enemy.health > 0 && !enemy.dormant && targets.contains(&enemy.guid)
                            && shot.iter().chain([&tick]).any(|out| enemy_hp(&out.replies, enemy.guid) == Some(0))
                    }).count() as u32;
                    qualifying += deaths;
                    if !wrong_room {
                        earned = (earned + deaths).min(needed);
                    }
                    assert_eq!(counts(&self.game, id)[i], earned, "quest {id}, battle {battle}, target {target:?}");
                }
                if let Some((guid, pos)) = &mut escort {
                    for p in &tick.replies {
                        if p.starts_with(&[125, 0]) && p[2..10] == guid.to_le_bytes() {
                            *pos = [10, 14, 18].map(|a| f32::from_le_bytes(p[a..a + 4].try_into().unwrap()));
                        }
                    }
                }
                if shot.iter().chain([&tick]).flat_map(|out| &out.replies).any(|p| {
                    p.starts_with(&[35, 0, 2, 0]) && p[4..12] == fight.guid(None).to_le_bytes()
                }) {
                    opened = true;
                    break;
                }
            }
            assert!(opened, "quest {id}, battle {battle} did not open the exit; {earned}/{needed}");
            assert_eq!(counts(&self.game, id)[i], earned, "quest {id}: exit only opened");
            if id == CONSUMED {
                assert_eq!(counts(&self.game, id), [1, 1, 1, 0, 0]);
                if wins == 0 {
                    // The walkthrough explicitly allows taking the prize and coming back.
                    self.take_exit(&mut arena, fight);
                    quest_battle::leave(&mut self.game, &arena, &mut self.now);
                    assert_eq!(counts(&self.game, id), [1, 1, 1, 0, 0]);
                    assert_eq!(self.game.npc_model(door.guid), Some(404));
                    wins += 1;
                    continue;
                }
                arena.position = fight.points["relic"][0];
                for _ in 0..=18 {
                    self.now += 1000;
                    self.game.tick(&arena, self.now).unwrap();
                }
                assert_eq!(counts(&self.game, id)[i], 0, "dialogue is not a defeat");
                assert!(targets.contains(&quest_battle::target(&self.game).guid));
                quest_battle::kill(&mut self.game, &mut arena, &mut self.now);
                assert_eq!(counts(&self.game, id), [1, 1, 1, 1, 0]);
                earned = 1;
                assert_eq!(self.game.npc_model(door.guid), None);
            }
            if id == 3030038 {
                assert_eq!(counts(&self.game, id), [1, 1, 0], "duel before the door, not a Mayor report");
                assert!(!self.game.can_join_group_battle(battle));
            }
            if id == 3010033 {
                assert_eq!(counts(&self.game, id), [1, 0]);
                assert!(!self.game.can_join_group_battle(battle));
            }
            match (id, battle) {
                (3150002, 14055) => assert_eq!(counts(&self.game, id), [3, 0]),
                (3150003, 14013) => assert_eq!(counts(&self.game, id), [1, before + 2, 0],
                    "only the two Bouncers count; the return to Morninglory is separate"),
                (3010026, 14050) => assert_eq!(counts(&self.game, id), [12, 0]),
                (3010027, 14011) => assert_eq!(counts(&self.game, id), [1, 1, 10, 0]),
                (3010028, 14012) => assert_eq!(counts(&self.game, id), [1, 1, 0]),
                (3010034, 14008) => assert_eq!(counts(&self.game, id), [12, 0]),
                (3030022, 14010) => assert_eq!(earned, (before + 18).min(20), "Boomers do not count"),
                (3030022, 14038) => assert_eq!(counts(&self.game, id), [20, 10, 4, 0],
                    "both snake hunts finish on the same trip; the return is separate"),
                (3010031, 14011) => assert_eq!(earned - before, 14, "neither boss nor starter counts"),
                (3010031, 14012) => assert_eq!(counts(&self.game, id), [28, 10, 0]),
                (3110014, 14006) => assert_eq!(earned - before, 12, "no Captain or Snapper credit"),
                (3110014, 14083) => assert_eq!(earned - before, 3, "Niobe is not a fourth ninja"),
                (3110019, 14082) => assert_eq!(counts(&self.game, id), [before + 10, 0, 0, 0]),
                (3110019, 14037) => assert_eq!(counts(&self.game, id), [20, 20, 1, 30],
                    "the serpent, regular snakes and forest Floren count during the same visit"),
                _ => {}
            }
            if id == 3010010 {
                let expected = match battle {
                    14017 => [15, 0, 0, 0, 0],
                    13003 => [15, 18, 10, 2, 0],
                    _ => unreachable!(),
                };
                assert_eq!(counts(&self.game, id), expected, "one visit, no report on clear");
            }
            if id == 3110023 {
                assert_eq!(counts(&self.game, id), [1, 1, 0], "still owe Michi a report");
            }
            if id == 3030036 && battle == 14040 {
                assert_eq!(earned - before, 6, "six Operatives, no Tricksters or Mailbit");
            } else if id == 3030036 && battle == 14041 {
                assert_eq!(counts(&self.game, id), [12, 10, 0], "fixed Bruisers suffice in one visit");
            } else if id == 3030042 && battle == 14008 {
                assert_eq!(counts(&self.game, id), [20, 10, 2, 0, 0], "the Fort cannot supply Brugo");
            }
            if battle == 14066 {
                assert_eq!((earned, needed), (9, 9), "one clear must send the player back to Chaggis");
            } else if battle == 14070 {
                assert_eq!(counts(&self.game, id), [6, 3, 0], "both species in one clear, not the return talk");
            }
            if id == 3160033 {
                assert_eq!(counts(&self.game, id), [1, 1, 0, 0], "Hailstorm alone cannot free Sven");
                let site = npc_quest_chain::pickups("quest-sven-q3160033").remove(0);
                arena.position = site.position;
                self.game.update_npc_visibility(&arena).unwrap();
                self.game.take_group_credits();
                // Hailstorm's helpers fight on after his fall and may knock the player out, by how
                // the random power-ups healed. Then Sven waits, and answers once the player stands.
                let stand = [41, 0, 122, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                self.now += 100;
                send(&mut self.game, &arena, &stand, self.now);
                self.now += 5_000; // Past the grace after standing up (`fight_grace_ms`).
                self.game.receive_arena_damage(u32::MAX, self.now).unwrap();
                assert_eq!(self.game.state().encounter.unwrap().player_health, 0);
                let down = send(&mut self.game, &arena, &npc_interact(site.guid), self.now);
                assert!(!npc_quest_chain::removed(&down, site.guid));
                assert_eq!(counts(&self.game, id), [1, 1, 0, 0], "a knocked-out player frees nobody");
                self.now += 100;
                let up = send(&mut self.game, &arena, &stand, self.now);
                assert!(up.zoning.is_none() && up.replies.iter().any(|p| p.starts_with(&[41, 0, 126, 0])));
                self.now += 100;
                let talk = send(&mut self.game, &arena, &npc_interact(site.guid), self.now);
                assert!(npc_quest_chain::removed(&talk, site.guid));
                assert!(talk.replies.iter().any(|p| p.starts_with(&[15, 0, 4, 0])
                    && p[4..12] == site.guid.to_le_bytes() && p[12..16] == 116354i32.to_le_bytes()));
                assert!(self.game.take_group_credits().is_empty());
                let stale = send(&mut self.game, &arena, &npc_interact(site.guid), self.now + 1);
                assert!(!npc_quest_chain::removed(&stale, site.guid));
                assert_eq!(counts(&self.game, id), [1, 1, 1, 0]);
            }
            self.take_exit(&mut arena, fight);
            if clear {
                earned = counts(&self.game, id)[i];
                assert_eq!(earned, 1, "quest {id}: taking the exit from {battle}");
            } else if wrong_room || drop {
                assert!(qualifying > 0, "quest {id}, battle {battle}: no matching enemies defeated");
            } else {
                assert!(earned > before, "quest {id}, battle {battle}: no qualifying kills");
            }
            quest_battle::leave(&mut self.game, &arena, &mut self.now);
            assert_eq!(counts(&self.game, id)[i], earned, "quest {id}: return from {battle}");
            wins += 1;
            if wrong_room {
                assert_eq!(earned, 0, "quest {id}: {battle} is not the requested encounter");
                println!("quest {id}: wrong fight {battle}, {qualifying} targets, zero credit");
                return;
            }
            assert!(!drop || wins < 20, "quest {id} stuck at {earned}/{needed} in {battle}");
        }
        println!("quest {id}: {earned}/{needed}, {wins} clears of {battle} in {}", scene.scene);
    }

    pub(super) fn take_exit(&mut self, arena: &mut CharacterState, fight: &Fight) {
        arena.position = fight.exit_spot();
        self.now += 500;
        let clothing = |game: &Gameplay| {
            let pool = &fight.rewards.bonus_by_job[&npc_quest_chain::active_job(game)];
            game.state().inventory.items.iter().filter(|item| pool.contains(&item.definition_id))
                .map(|item| item.count).sum::<u32>()
        };
        let bonus = matches!(fight.id, 14016 | 14042).then(|| clothing(&self.game));
        send(&mut self.game, arena, &npc_interact(fight.guid(None)), self.now);
        assert_eq!(self.game.state().encounter.unwrap().active.unwrap().phase, EncounterPhase::Won);
        if let Some(before) = bonus {
            let gained = clothing(&self.game) - before;
            // Howling Hills also has Rubber Match gear on its Brawler wheel.
            if fight.id == 14016 {
                assert!((1..=2).contains(&gained), "rescuing three cubs awards clothing");
            } else {
                assert_eq!(gained, 1, "three Hedge Knights award one Brawler piece");
            }
        }
    }

    /// Trail of Betrayal: report to the sentry, walk with the captains from tower to tower,
    /// speak to Brutus and beat him when he shows his colours.
    fn capture_the_towers(&mut self, arena: &mut CharacterState, fight: &Fight) {
        let actor = |key: &str| {
            let slot = fight.roster.iter().position(|a| a.key == key).unwrap();
            (fight.guid(Some(slot)), fight.roster[slot].spot)
        };
        let far = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let (sentry, (captain, mut at)) = (actor("sentry"), actor("captain_1"));
        let (traitor, boss) = (actor("traitor"), actor("boss").0);
        arena.position = sentry.1;
        self.now += 500;
        send(&mut self.game, arena, &npc_interact(sentry.0), self.now);
        for round in 0..4_000 {
            let run = self.game.state().encounter.unwrap().active.unwrap();
            assert_eq!(run.phase, EncounterPhase::Fighting, "round {round}, captain at {at:?}");
            if run.enemies.iter().any(|e| e.guid == boss && !e.dormant) {
                self.kill_named(arena, fight, "boss");
                return;
            }
            self.now += 250;
            arena.position = at;
            let mut out = vec![self.game.tick(arena, self.now).unwrap()];
            if round % 3 == 0 {
                let near = run.enemies.iter()
                    .filter(|e| e.health > 0 && !e.dormant && far(e.position, at) < 14.0)
                    .filter(|e| fight.roster.iter().enumerate()
                        .any(|(n, a)| fight.guid(Some(n)) == e.guid && a.side == Side::Enemy))
                    .min_by_key(|e| far(e.position, at) as u32);
                if let Some(e) = near {
                    arena.position = e.position;
                    out.push(send(&mut self.game, arena, &npc_select(e.guid, 103), self.now));
                } else if far(at, traitor.1) < 20.0 {
                    arena.position = traitor.1;
                    out.push(send(&mut self.game, arena, &npc_interact(traitor.0), self.now));
                }
            }
            for p in out.iter().flat_map(|o| &o.replies) {
                if p.starts_with(&[125, 0]) && p[2..10] == captain.to_le_bytes() {
                    at = [10, 14, 18].map(|a| f32::from_le_bytes(p[a..a + 4].try_into().unwrap()));
                }
            }
        }
        panic!("Brutus never showed his colours; captain at {at:?}");
    }

    /// Each villager waits for the fall of its own guards; a click before that frees nobody.
    fn free_villagers(&mut self, mut arena: CharacterState, fight: &Fight) {
        let click = |c: &mut Self, arena: &mut CharacterState, slot: usize| {
            arena.position = fight.roster[slot].spot;
            c.now += 500;
            send(&mut c.game, arena, &npc_interact(fight.guid(Some(slot))), c.now);
            c.now += 500;
            c.game.tick(arena, c.now).unwrap();
        };
        for (freed, key) in ["villager_1", "villager_2", "villager_3"].into_iter().enumerate() {
            let slot = fight.roster.iter().position(|a| a.key == key).unwrap();
            let tag = fight.roster[slot].guarded_by.clone().unwrap();
            click(self, &mut arena, slot);
            assert_eq!(counts(&self.game, VILLAGERS), [freed as u32, 0], "{key} is still guarded");
            for guard in fight.roster.iter().filter(|a| a.tags.contains(&tag)) {
                self.kill_named(&mut arena, fight, &guard.key);
            }
            click(self, &mut arena, slot);
            assert_eq!(counts(&self.game, VILLAGERS), [freed as u32 + 1, 0], "{key}");
        }
        quest_battle::leave(&mut self.game, &arena, &mut self.now);
        assert_eq!(counts(&self.game, VILLAGERS), [3, 0]);
    }

    fn reunite_cubs(&mut self, arena: &mut CharacterState, fight: &Fight) {
        let mut following = BTreeSet::new();
        for (slot, actor) in fight.roster.iter().enumerate().filter(|(_, a)| a.key.starts_with("cub_")) {
            let guid = fight.guid(Some(slot));
            arena.position = actor.spot;
            self.now += 100;
            send(&mut self.game, arena, &npc_interact(guid), self.now);
            following.insert(guid);
        }
        assert_eq!(following.len(), 3);
        arena.position = fight.roster.iter().find(|s| s.key == "mother").unwrap().spot;
        for _ in 0..120 {
            self.now += 250;
            let tick = self.game.tick(arena, self.now).unwrap();
            for p in tick.replies {
                if p.starts_with(&[15, 0, 4, 0]) && p[12..16] == 140093_i32.to_le_bytes() {
                    let cub = u64::from_le_bytes(p[4..12].try_into().unwrap());
                    assert!(following.remove(&cub), "unexpected or duplicate reunion");
                }
            }
            if following.is_empty() {
                return;
            }
        }
        panic!("cubs not reunited: {following:?}");
    }
}
