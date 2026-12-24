//! Play the shipped Games-window boards, including the actual falls and chain scores.
use super::*;
use gateway_vendor::count_definition;
use mining_quest_chain::{type8_frame, type8_payload};
use npc_quest_chain::counts;
use osfr_tools::{
    activity_portal, harvesting, mail_sorting,
    mining::{self, Type8BoardSpec, Type8Engine, Type8Phase, Type8Run},
};
use serde_json::Value;
use std::sync::LazyLock;

#[path = "gathering/moves.rs"]
mod moves;
#[path = "gathering/digs.rs"]
mod digs;

pub(super) fn dig(q: &RawQuest) -> bool {
    q.objectives.iter().any(|o| matches!(o["minigame_id"].as_u64(), Some(57 | 681..=683)))
}

pub(super) struct Board {
    row: Option<u32>,
    job: i32,
    spec: Type8BoardSpec,
    powers: BTreeMap<u16, usize>,
}

static BOARDS: LazyLock<BTreeMap<i32, Board>> = LazyLock::new(|| {
    let root = content_dir();
    let rows = activity_portal::load_live(&root).unwrap();
    let mut boards = BTreeMap::new();
    for (file, home, first) in [
        (
            mining::CONTENT_FILE,
            mining::MINING_GAME_ID,
            mining::FIRST_MINING_INSTANCE,
        ),
        (harvesting::CONTENT_FILE, 111, harvesting::FIRST_INSTANCE_ID),
        (mail_sorting::CONTENT_FILE, mail_sorting::GAME_ID, mail_sorting::FIRST_INSTANCE_ID),
    ] {
        let engine = Type8Engine::load(&root, file, home, first, None).unwrap();
        let data = read_json(&root.join(file));
        for (id, spec) in engine.games() {
            let row = rows
                .iter()
                .find(|r| r.entry_type == 2 && r.content_id == id as u32)
                .map(|r| r.id);
            let powers = data["powerup_definitions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    (
                        p["value"].as_u64().unwrap() as u16,
                        p["power"].as_u64().unwrap() as usize,
                    )
                })
                .collect();
            boards.insert(
                id,
                Board {
                    row,
                    job: engine.profile_id(),
                    spec: spec.clone(),
                    powers,
                },
            );
        }
    }
    boards
});

fn item(step: &Value) -> Option<i32> {
    let key = match step["kind"].as_str()? {
        "gather_resource" => "resource_id",
        "collect_item" => "item_id",
        _ => return None,
    };
    Some(step[key].as_i64()? as i32)
}

pub(super) fn board(quest: &RawQuest, step: &Value) -> Option<i32> {
    if step["kind"] == "finish_minigame" {
        let id = step["minigame_id"].as_i64()? as i32;
        return BOARDS.get(&id)?.row.map(|_| id);
    }
    let target = item(step)?;
    if quest.id == 3_020_033 {
        return Some(if target == 2739 { 335 } else { 336 });
    }
    // Stay on the farm that grows the whole order, not the first one selling a shared crop.
    let offers = |b: &Board, id| b.spec.outputs.iter().any(|o| o.definition_id == id);
    BOARDS
        .iter()
        .filter(|(_, b)| b.row.is_some() && offers(b, target))
        .max_by_key(|(_, b)| {
            quest
                .objectives
                .iter()
                .filter_map(item)
                .filter(|&id| offers(b, id))
                .count()
        })
        .map(|(&id, _)| id)
}

pub(super) fn smelt_recipe(goal: &Value) -> Option<u32> {
    match (goal["kind"].as_str(), goal["recipe_id"].as_u64()) {
        (Some("craft_recipe"), Some(id @ 4..=7)) => Some(id as u32),
        (Some("finish_minigame"), _) if goal["minigame_id"] == 137 => Some(8),
        _ => None,
    }
}

pub(super) fn train<'a>(
    state: &mut GameplayState,
    quests: impl Iterator<Item = &'a RawQuest>,
    fixture: &Fixture,
) {
    let profiles = state.profiles.as_mut().unwrap();
    let mut rank = 0;
    let mut postman = 0;
    for q in quests {
        for recipe in q.objectives.iter().filter_map(smelt_recipe) {
            profiles.unlocked.insert(mining::MINER_PROFILE_ID);
            rank = rank.max(mining::rank_floor(if recipe == 8 { 99 } else { 97 }));
            state.inventory.coins = 1_000;
            state.learned_recipes.insert(recipe);
        }
        if gems(q) {
            profiles.unlocked.insert(mining::MINER_PROFILE_ID);
            rank = rank.max(mining::rank_floor(mining::RICH_GOLD_MINING_GAME_ID));
        }
        for id in q.objectives.iter().filter_map(|o| board(q, o)) {
            profiles.unlocked.insert(BOARDS[&id].job);
            rank = rank.max(mining::rank_floor(id));
            postman = postman.max(mail_sorting::rank_floor(id));
        }
    }
    if rank > 0 || postman > 0 {
        let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
        for (job, level) in [(mining::MINER_PROFILE_ID, rank), (mail_sorting::POSTMAN_PROFILE_ID, postman)] {
            if level > 0 {
                let xp = profiles.experience.entry(job).or_default();
                *xp = (*xp).max(curves[&job].xp_for(level));
            }
        }
    }
}

pub(super) fn fixture() -> Fixture {
    let fixture = Fixture::new();
    for file in [
        mining::CONTENT_FILE,
        harvesting::CONTENT_FILE,
        "activity_catalogue.json",
    ] {
        fixture.copy_content(file);
    }
    for file in ["item-table.json", "job_xp_curve.json"] {
        std::fs::copy(
            content_dir().with_file_name("release").join(file),
            fixture.path().join(file),
        )
        .unwrap();
    }
    fixture
}

pub(super) fn gems(q: &RawQuest) -> bool {
    matches!(q.id, 3020028 | 3020029)
}

#[test]
fn anata_takes_only_the_stones_mined_for_each_order() {
    let fixture = fixture();
    fixture.copy_content("mining_nodes.json");
    check_records(fixture, "Anata gemstone", gems);
}

#[test]
fn two_smelts_supply_each_ten_bar_order() {
    let fixture = fixture();
    fixture.copy_content("recipes.json");
    check_records(fixture, "smelting", |q| matches!(q.id, 3020002 | 3100022));
}

#[test]
fn miner_records_require_the_iron_score_gold_ore_and_plunkawugs_grade() {
    let fixture = fixture();
    fixture.copy_content("recipes.json");
    check_records(fixture, "Miner records", |q| matches!(q.id, 3100017 | 3100025 | 3956080));
}

#[test]
fn gathering_boards_require_rucks_scores_on_completed_runs() {
    check_records(fixture(), "Rucks", |q| {
        matches!(q.id, 3953285 | 3953168 | 3953373)
    });
}

fn sorts_mail(q: &RawQuest) -> bool {
    q.objectives.iter().any(|o| matches!(o["minigame_id"].as_u64(), Some(376..=381)))
}

#[test]
fn mail_orders_pay_only_after_their_town_board_and_remaining_errands() {
    let fixture = fixture();
    fixture.copy_content(mail_sorting::CONTENT_FILE);
    // The opening reference lacks the Postman outfit needed on a festival job switch.
    std::fs::copy(
        content_dir().with_file_name("release").join("profiles.json"),
        fixture.path().join("profiles.json"),
    ).unwrap();
    fixture.copy_content("quest_nodes.json");
    fixture.copy_content("world_challenges.json");
    check_records(fixture, "mail sorting", sorts_mail);
}

#[test]
fn gathering_boards_pay_their_quests_from_real_chains_and_falls() {
    let fixture = fixture();
    fixture.copy_content("mining_nodes.json");
    check_records(fixture, "gathering", |q| {
        // The record challenges and Rucks have their own boundary runs above.
        !matches!(q.id, 3100017 | 3100025 | 3953285 | 3953168 | 3953373)
            && !sorts_mail(q)
            && q.objectives.iter().any(|o| board(q, o).is_some())
            && q.objectives.iter().all(|o| {
                matches!(o["kind"].as_str(), Some("talk_to_npc" | "visit_position"))
                    || board(q, o).is_some()
            })
    });
}

#[test]
fn an_empty_timed_harvest_loses_without_granting_a_win_or_items() {
    let mut game = Type8Engine::load(
        &content_dir(),
        harvesting::CONTENT_FILE,
        111,
        harvesting::FIRST_INSTANCE_ID,
        None,
    )
    .unwrap();
    game.begin(harvesting::CHEF_PROFILE_ID).unwrap();
    let instance = game.state().active.as_ref().unwrap().instance_id;
    game.handle(&type8_frame(5, instance)).unwrap();
    let movie = |msg: &str| type8_payload(instance, msg);
    for msg in [
        "OnConnectMsg",
        "OnStartGameMsg",
        "OnStartLevelMsg",
        "FRServer_Pause\ttrue",
    ] {
        game.handle(&movie(msg)).unwrap();
    }
    game.tick(20_000).unwrap();
    assert_eq!(game.state().active.as_ref().unwrap().remaining_ms, 135_000);
    game.handle(&movie("FRServer_Pause\tfalse")).unwrap();
    game.tick(134_999).unwrap();
    assert_eq!(
        game.state().active.as_ref().unwrap().phase,
        Type8Phase::Playing
    );
    let stop = game.tick(1).unwrap();
    assert_eq!(
        game.state().active.as_ref().unwrap().phase,
        Type8Phase::Lost
    );
    assert!(stop.transaction.is_none());
    let next = game.handle(&movie("OnNextLevelMsg")).unwrap();
    assert!(next.transaction.is_none() && !next.completed);
    let out = game.handle(&movie("FRServer_GameOver")).unwrap();
    let over = out
        .replies
        .iter()
        .find(|p| p.starts_with(&[39, 0, 18]))
        .unwrap();
    assert_eq!(over[15], 0);
    assert_eq!(over[20..24], 135_u32.to_le_bytes());
    assert_eq!(game.state().completed, 0);
}

impl Client {
    fn run(&self, job: i32) -> Type8Run {
        let state = self.game.state();
        let current = match job {
            mining::MINER_PROFILE_ID => state.mining,
            harvesting::CHEF_PROFILE_ID => state.harvesting,
            mail_sorting::POSTMAN_PROFILE_ID => state.mail_sorting,
            osfr_tools::artifact_hunt::ADVENTURER_PROFILE_ID => state.artifact_hunt,
            _ => panic!("unknown board profile {job}"),
        };
        current
            .unwrap()
            .active
            .expect("Games window did not open the gathering board")
    }

    /// One move of the test's own player. The server answers a move it refuses with the board
    /// instead of an error, so a player that has gone wrong must be caught here.
    fn make_move(&mut self, b: &Board, run: &Type8Run, action: &str) -> Type8Run {
        self.send(type8_payload(run.instance_id, action)).unwrap_or_else(|e| panic!("{action}: {e}"));
        let next = self.run(b.job);
        let seen = |r: &Type8Run| (r.board.clone(), r.score, r.collected.clone());
        assert!(seen(&next) != seen(run), "the board refused {action}");
        if next.reshuffles != run.reshuffles {
            // The movie takes no move while it lays out the new board.
            self.now += 1_500;
        }
        next
    }

    pub(super) fn play_board(&mut self, id: i32, score: u32, target: Option<i32>) -> u32 {
        let b = &BOARDS[&id];
        let packet = if let Some(row) = b.row {
            [&[167, 0, 1, 2][..], &row.to_le_bytes(), &[0; 4]].concat()
        } else {
            // Node-only boards start in-world. A paid vein disappears on
            // the first idle tick and regrows after a minute.
            let nodes = npc_quest_chain::shipped_nodes();
            let node = nodes.actors().filter(|n| nodes.game_id(n.guid) == Some(id))
                .min_by_key(|n| n.guid).unwrap();
            self.at = character_at_for(CHARACTER, 0, node.position);
            self.now += 61_000;
            self.game.tick(&self.at, self.now).unwrap();
            npc_interact(node.guid)
        };
        let opened = self.send(packet).unwrap();
        assert!(opened.changed, "game {id} refused: {:?}", opened.replies);
        let instance = self.run(b.job).instance_id;
        self.send(type8_frame(5, instance)).unwrap();
        let movie = |text: &str| type8_payload(instance, text);
        for msg in ["OnConnectMsg", "OnStartGameMsg", "OnStartLevelMsg"] {
            self.send(movie(msg)).unwrap();
        }
        let started = self.now;
        let mut run = self.run(b.job);
        let farm = b.job == harvesting::CHEF_PROFILE_ID;
        let mut at_quota = None;
        let mut elapsed = None;
        for _ in 0..500 {
            if !farm && run.phase == Type8Phase::LevelComplete {
                break;
            }
            assert_eq!(run.phase, Type8Phase::Playing);
            if farm
                && b.spec
                    .goals
                    .iter()
                    .zip(&run.collected)
                    .all(|(g, &n)| n >= g.quota)
            {
                // The original keeps accepting chains after the goals light up.
                let first = *at_quota.get_or_insert(run.score);
                if run.score > first && run.score >= score {
                    assert!(run.remaining_ms > b.spec.duration_seconds * 1000);
                    self.send(movie("OnNextLevelMsg")).unwrap();
                    self.send(movie("FRServer_Pause\ttrue")).unwrap();
                    // The clock runs until the pause arrives.
                    let duration = self.run(b.job).remaining_ms;
                    let played = self.now - started + u64::from(duration);
                    elapsed = Some((played / 1000) as u32);
                    self.now += 1_000;
                    self.game.tick(&self.at, self.now).unwrap();
                    assert_eq!(self.run(b.job).remaining_ms, duration);
                    self.send(movie("FRServer_Pause\tfalse")).unwrap();
                    self.now += u64::from(duration) - 260;
                    self.game.tick(&self.at, self.now).unwrap();
                    assert_eq!(self.run(b.job).phase, Type8Phase::Playing);
                    self.now += 260;
                    let stop = self.game.tick(&self.at, self.now).unwrap();
                    let won = b"OnStopLevel\t1\ttrue";
                    assert!(
                        stop.replies
                            .iter()
                            .any(|p| p.windows(won.len()).any(|s| s == won))
                    );
                    run = self.run(b.job);
                    assert_eq!(run.remaining_ms, 0);
                    break;
                }
            }
            if let Some(idle) = b.idle(&run) {
                self.send(movie(&idle)).unwrap();
            }
            let action = b.action(&run, target, !farm && run.score < score);
            run = self.make_move(b, &run, &action);
        }
        assert_eq!(
            run.phase,
            Type8Phase::LevelComplete,
            "game {id}: {:?}",
            run.collected
        );
        assert!(run.chains > 0);
        // Only the server's 39/18 result can establish a score, not the movie's report.
        self.send(movie("FRServer_ScoreSet\t999999")).unwrap();
        let before = |client: &Self, item| count_definition(client.game.inventory_state(), item);
        let quantities: Vec<_> = b
            .spec
            .outputs
            .iter()
            .map(|o| before(self, o.definition_id))
            .collect();
        self.send(movie("OnNextLevelMsg")).unwrap();
        let results = self.send(movie("FRServer_GameOver")).unwrap();
        let over = results
            .replies
            .iter()
            .find(|p| p.starts_with(&[39, 0, 18]))
            .unwrap();
        assert_eq!(over[11..15], id.to_le_bytes());
        assert_eq!(over[15], 1);
        assert_eq!(over[24..28], run.score.to_le_bytes());
        if let Some(seconds) = elapsed {
            assert_eq!(over[20..24], seconds.to_le_bytes());
        }
        self.send(movie("OnNextLevelMsg")).unwrap();
        assert!(
            !self
                .send(movie("FRServer_GameOver"))
                .unwrap()
                .replies
                .iter()
                .any(|p| p.starts_with(&[39, 0, 18]))
        );
        for (o, old) in b.spec.outputs.iter().zip(quantities) {
            let k = b
                .spec
                .goals
                .iter()
                .position(|g| g.value == o.value)
                .unwrap();
            let earned = run.collected[k] / b.spec.goals[k].per_reward * o.cluster_quantity;
            assert_eq!(
                before(self, o.definition_id),
                old + earned,
                "game {id}, item {}",
                o.definition_id
            );
        }
        self.send(vec![26, 0, 42, 0]).unwrap();
        if b.row.is_none() {
            self.now += 100;
            self.game.tick(&self.at, self.now).unwrap();
        }
        println!(
            "game {id}: {} chains, bins {:?}, score {}",
            run.chains, run.collected, run.score
        );
        run.score
    }

    pub(super) fn smelt_order(&mut self, quest: &RawQuest, index: usize) {
        use gateway_vendor::coin_buy_packet;
        use osfr_tools::npc_interaction::decode_coin_merchant_list_165_10;
        let goal = &quest.objectives[index];
        let recipe = smelt_recipe(goal).unwrap();
        let graded = recipe == 8;
        let needed = if graded { 1 } else { goal["quantity"].as_u64().unwrap() as u32 };
        let rounds = if graded { 2 } else { needed.div_ceil(5) };
        let (board, ore, flux, bars) = match recipe {
            4 => (91, 2739, 879, 21785),
            5 => (93, 2740, 880, 21786),
            6 => (95, 2741, 881, 21787),
            7 => (97, 2742, 882, 21788),
            8 => (99, 2743, 883, 21789),
            _ => panic!("no smelting route for {}", quest.id),
        };
        let vendor = if quest.id == 3020002 { 9_000_000_034 } else { 9_500_000_805 };
        let bag = |c: &Client, item| count_definition(c.game.inventory_state(), item);
        // Silver Mining has an eight-ore quota; one board need not fund both runs.
        while bag(self, ore) < rounds * 5 {
            let before = bag(self, ore);
            self.play_board(board, 0, Some(ore));
            assert!(bag(self, ore) > before);
        }
        assert_eq!(counts(&self.game, quest.id)[index], 0, "ore is not bars");
        let actor;
        (self.at, actor) = shipped().giver(CHARACTER, vendor).unwrap();
        let menu = self.send(npc_interact(actor)).unwrap();
        let shop = menu_option(&menu, 30_139);
        let opened = self.send(npc_select(actor, shop)).unwrap();
        let packet = opened.replies.iter().find(|p| p.starts_with(&[165, 0, 10, 0])).unwrap();
        let window = decode_coin_merchant_list_165_10(packet).unwrap();
        let before = bag(self, flux);
        self.send(coin_buy_packet(actor, window.fields[0], flux, rounds * 3)).unwrap();
        assert_eq!(bag(self, flux), before + rounds * 3);
        let (site, guid) = match quest.id {
            3020038 => ([903.6693, -0.93243, 1975.7606], 100_000_090_115),
            3020034 | 3020036 | 3020040 => ([574.93256, 88.93266, 1978.0752], 100_000_090_114),
            _ => ([-2631.933, 0.03999766, -216.5819], 100_000_004_582),
        };
        self.at = character_at_for(CHARACTER, 0, site);
        let furnace = self.send(npc_interact(guid)).unwrap();
        assert!(furnace.replies.iter().any(|p| p.starts_with(&[26, 0, 25, 0, 9])));
        for round in 1..=rounds {
            let stock = [ore, flux, bars].map(|item| bag(self, item));
            self.send([&[26, 0, 24, 0][..], &recipe.to_le_bytes()].concat()).unwrap();
            let instance = self.game.state().smelting.unwrap().active.unwrap().instance_id;
            let text = |s: &str| smelting_movie::payload_packet(instance, s).unwrap();
            self.send(type8_frame(5, instance)).unwrap();
            self.send(text("FRServer_ReadyForGameData")).unwrap();
            if graded {
                // A score reported before the mold is no result.
                self.send(text("FRServer_ScoreSet\t999999")).unwrap();
                assert_eq!(counts(&self.game, quest.id)[index], 0);
            }
            for stage in 101..=104 {
                for kind in 0..4 {
                    self.send(text(&format!("FRServer_StatUpdate\t{stage}\t{kind}\t1)"))).unwrap();
                }
            }
            // The movie reports its bars before the win; the mold pays 500 points for each.
            self.send(text("FRServer_StatUpdate\t-1\t8\t5)")).unwrap();
            let score = if graded { 19_998 + round } else { 3_400 };
            self.send(text(&format!("FRServer_GameWon\t{score}\t10"))).unwrap();
            self.send(vec![26, 0, 42, 0]).unwrap();
            assert_eq!(bag(self, ore), stock[0] - 5);
            assert_eq!(bag(self, flux), stock[1] - 3);
            assert_eq!(bag(self, bars), stock[2] + 5);
            let credit = if graded { u32::from(score >= 20_000) } else { (round * 5).min(needed) };
            assert_eq!(counts(&self.game, quest.id)[index], credit, "smelt score {score}");
        }
        if let Some(job) = quest.job {
            self.send(npc_quest_chain::select_job(job)).unwrap();
        }
    }

    pub(super) fn mine_order(&mut self, quest: &RawQuest, index: usize) {
        let step = &quest.objectives[index];
        let item = step["item_id"].as_i64().unwrap() as i32;
        let needed = step["quantity"].as_u64().unwrap() as u32;
        let (&game, _) = BOARDS.iter().find(|(_, b)| b.job == mining::MINER_PROFILE_ID
            && b.spec.outputs.iter().any(|o| o.definition_id == item)).unwrap();
        let before = counts(&self.game, quest.id);
        for _ in 0..needed * 4 {
            if count_definition(self.game.inventory_state(), item) >= needed {
                assert_eq!(counts(&self.game, quest.id), before, "mining is not delivery");
                self.send(npc_quest_chain::select_job(quest.job.unwrap())).unwrap();
                return;
            }
            self.play_board(game, 0, Some(item));
        }
        panic!("quest {}: could not mine {needed} of {item}", quest.id);
    }

    pub(super) fn play_boards(&mut self, quest: &RawQuest, index: usize, id: i32) {
        let step = &quest.objectives[index];
        let get = |c: &Self| counts(&c.game, quest.id)[index];
        let total = step["quantity"]
            .as_u64()
            .or_else(|| step["count"].as_u64())
            .unwrap() as u32;
        if quest.id == 3100025 { assert_eq!((id, total), (99, 40)); }
        let minimum = match quest.id {
            3100017 => 100_000,
            3953285 => 50_000,
            3953168 => 65_000,
            3953373 => 70_000,
            _ => 0,
        };
        println!(
            "quest {} step {}: game {id}, need {total} at {minimum}",
            quest.id,
            index + 1
        );
        if quest.id == 3_020_033 && index == 0 {
            self.play_board(91, 0, Some(2739));
            assert_eq!(counts(&self.game, quest.id), [0, 0], "ordinary copper is not valley ore");
        }
        if id == 381 {
            // Neither Vixie's contest nor the festival gift is in Sanctuary's mail.
            let before = counts(&self.game, quest.id);
            self.play_board(mail_sorting::GAME_ID, 0, None);
            assert_eq!(counts(&self.game, quest.id), before);
        }
        if minimum > 0 {
            assert!(self.play_board(id, 0, None) < minimum);
            assert_eq!(get(self), 0, "a low-scoring win must not beat the record");
        }
        for _ in 0..total + 3 {
            let old = get(self);
            if old == total {
                if quest.id == 3_020_033 && index == 1 {
                    self.send(npc_quest_chain::select_job(quest.job.unwrap())).unwrap();
                }
                return;
            }
            let before = counts(&self.game, quest.id);
            let mut expected = before.clone();
            let start = index + usize::from(step["kind"] == "finish_minigame");
            let ingredients = quest
                .objectives
                .iter()
                .enumerate()
                .skip(start)
                .take_while(|(_, o)| o["kind"] == "gather_resource");
            let quantity = |client: &Self, o: &Value| {
                count_definition(client.game.inventory_state(), item(o).unwrap())
            };
            let stock: Vec<_> = ingredients
                .clone()
                .map(|(_, o)| quantity(self, o))
                .collect();
            let points = self.play_board(id, minimum, item(step));
            for ((i, o), previous) in ingredients.zip(stock) {
                let received = quantity(self, o) - previous;
                let required = o["quantity"].as_u64().unwrap() as u32;
                expected[i] = required.min(before[i] + received);
            }
            if step["kind"] == "finish_minigame" {
                expected[index] = old + u32::from(points >= minimum);
            }
            if step["kind"] != "collect_item" {
                assert_eq!(
                    counts(&self.game, quest.id),
                    expected,
                    "quest {} game {id}",
                    quest.id
                );
            }
        }
        assert_eq!(get(self), total, "quest {}, step {step}", quest.id);
    }
}
