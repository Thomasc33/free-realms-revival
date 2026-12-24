//! Dig sites have one board. The public hunt has five, with different shapes and bins.
use super::*;
use osfr_tools::artifact_hunt::{self, ADVENTURER_PROFILE_ID as HUNT};

#[test]
fn dig_orders_count_levels_and_bowls_only_on_their_own_boards() {
    let fixture = fixture();
    fixture.copy_content(artifact_hunt::CONTENT_FILE);
    check_records(fixture, "artifact", dig);
}

fn board_for(game: i32, level: usize) -> Board {
    static HUNT_DATA: LazyLock<Value> = LazyLock::new(|| {
        read_json(&content_dir().join(artifact_hunt::CONTENT_FILE))
    });
    static BOARDS: LazyLock<BTreeMap<i32, Type8BoardSpec>> = LazyLock::new(|| {
        let engine = artifact_hunt::load(&content_dir(), None).unwrap();
        engine.games().map(|(i, spec)| (i, spec.clone())).collect()
    });
    let mut spec = BOARDS[&game].clone();
    if level > 1 {
        let levels = HUNT_DATA["levels"].as_array().unwrap();
        let current = &levels[level - 2];
        spec.selectable = serde_json::from_value(current["selectable"].clone()).unwrap();
        spec.goals = serde_json::from_value(current["goals"].clone()).unwrap();
        if let Some(shape) = levels[..level - 1].iter().rev().find_map(|l| l.get("shape")) {
            spec.shape = serde_json::from_value(shape.clone()).unwrap();
        }
    }
    let powers = HUNT_DATA["powerup_definitions"].as_array().unwrap().iter()
        .map(|p| (p["value"].as_u64().unwrap() as u16, p["power"].as_u64().unwrap() as usize))
        .collect();
    Board { row: None, job: HUNT, spec, powers }
}

impl Client {
    // Play the Games row with Howl of Hunger active. Branch at the same real chain to
    // distinguish a timer loss from each cancellation path and a failed verification.
    fn partial_hunt(&mut self, quest: u32) {
        let board = board_for(57, 1);
        let bowl = board.spec.goals.iter().position(|g| g.value == 407).unwrap();
        self.send([&[167, 0, 1, 2][..], &413u32.to_le_bytes(), &[0; 4]].concat()).unwrap();
        let id = self.run(HUNT).instance_id;
        let movie = |text: &str| type8_payload(id, text);
        self.send(type8_frame(5, id)).unwrap();
        for msg in ["OnConnectMsg", "OnStartGameMsg", "OnStartLevelMsg"] {
            self.send(movie(msg)).unwrap();
        }
        let mut run = self.run(HUNT);
        // Selectables at the lip still require a chain; a fall cannot collect them.
        let width = board.spec.width;
        let lip = run.board.iter().enumerate().position(|(i, v)| {
            board.spec.selectable.contains(v) && board.spec.shape.get(i + width) == Some(&4)
        }).unwrap();
        let fall = format!("OnLevelEventMsg\t50\t{}\t{}", lip % width, lip / width);
        // The move is refused: the movie gets this very board again and earns nothing.
        let refused = self.send(movie(&fall)).unwrap();
        let again = b"OnLevelEventMsg\t11\t1";
        assert!(refused.replies.iter().any(|p| p.windows(again.len()).any(|s| s == again)));
        let kept = self.run(HUNT);
        assert_eq!((&kept.board, &kept.tile_queue), (&run.board, &run.tile_queue));
        assert_eq!((&kept.collected, kept.score, kept.chains), (&run.collected, run.score, run.chains));
        // Moves made before that board is laid out again belong to the old one.
        self.now += 2_000;
        run = kept;
        for _ in 0..500 {
            if run.collected[bowl] != 0 {
                break;
            }
            if let Some(idle) = board.idle(&run) {
                self.send(movie(&idle)).unwrap();
            }
            run = self.make_move(&board, &run, &board.action(&run, None, false));
        }
        let earned = run.collected[bowl];
        assert!((1..10).contains(&earned));
        assert_eq!(counts(&self.game, quest)[0], 0);
        let profiles = self.game.state().profiles;
        let mismatch = format!("OnVerifyMsg\t{},{},999,", lip % width, lip / width);
        for packet in [
            type8_frame(6, id),
            movie("FRServer_GameClose"),
            vec![26, 0, 42, 0],
            movie(&mismatch),
        ]
        {
            let mut cancelled = self.game.clone();
            cancelled.handle_in_world(&packet, &self.at, self.now + 1).unwrap();
            assert!(cancelled.state().artifact_hunt.unwrap().active.is_none());
            cancelled.tick(&self.at, self.now + u64::from(run.remaining_ms)).unwrap();
            assert_eq!(counts(&cancelled, quest)[0], 0);
            assert_eq!(cancelled.state().profiles, profiles);
        }
        self.now += u64::from(run.remaining_ms);
        self.game.tick(&self.at, self.now).unwrap();
        assert_eq!(self.run(HUNT).phase, Type8Phase::Lost);
        assert_eq!(counts(&self.game, quest)[0], earned);
        for msg in ["FRServer_GameWon\t999999", "OnNextLevelMsg", "FRServer_GameOver", "FRServer_GameOver"] {
            self.send(movie(msg)).unwrap();
        }
        assert_eq!(counts(&self.game, quest)[0], earned);
        assert_eq!(self.game.state().profiles, profiles);
        assert_eq!(self.game.state().artifact_hunt.unwrap().completed, 0);
    }

    pub(in super::super) fn dig(&mut self, q: &RawQuest, index: usize) {
        let goal = &q.objectives[index];
        if goal["artifact_count"] == "best_level" {
            // The preceding Start and this counter belong to the very same run.
            assert_eq!(counts(&self.game, q.id)[index], 3);
            return;
        }
        let game = goal["minigame_id"].as_i64().unwrap() as i32;
        if q.id == 3955846 {
            let mut games = Client::new(self.game.clone(), self.at.clone());
            games.now = self.now;
            games.partial_hunt(q.id);
        }
        let request = match q.id {
            3953274 | 3955846 | 3958524 => {
                let guid = 100_000_001_469;
                let world = NpcVisibility::load(&content_dir()).unwrap();
                self.at = character_at_for(CHARACTER, 0, world.actor_position(guid).unwrap());
                npc_interact(guid)
            }
            3953370 => [&[167, 0, 1, 2][..], &413u32.to_le_bytes(), &[0; 4]].concat(),
            _ => {
                let sites = artifact_hunt::load_dig_sites(&content_dir()).unwrap();
                let site = sites.iter().find(|s| s.game_id == game as u32
                    && q.objectives[index - 1]["npc_id"] == s.npc_id).unwrap();
                let (at, actor) = shipped().giver(CHARACTER, site.npc_id).unwrap();
                self.at = at;
                let menu = self.send(npc_interact(actor)).unwrap();
                npc_select(actor, menu_option(&menu, site.name_id))
            }
        };
        let offer = self.send(request).unwrap();
        assert!(offer.replies.iter().any(|p| p.starts_with(&[39, 0, 16]) && p[11..15] == game.to_le_bytes()),
            "quest {}: no game {game} offer", q.id);
        let id = self.run(HUNT).instance_id;
        self.send(type8_frame(5, id)).unwrap();
        let movie = |msg| type8_payload(id, msg);
        self.send(movie("OnConnectMsg")).unwrap();
        assert_eq!(counts(&self.game, q.id)[index], 0);
        self.send(movie("OnStartGameMsg")).unwrap();
        let levels = match q.id { 3953274 | 3955846 | 3958524 => 5, 3953370 => 3, _ => 1 };
        for level in 1..=levels {
            let board = board_for(game, level);
            self.send(movie("OnStartLevelMsg")).unwrap();
            let mut run = self.run(HUNT);
            if q.id == 3955846 && level == 2 {
                // A timed-out bonus level settles only the earned primary and its bowls.
                let mut timeout = Client::new(self.game.clone(), self.at.clone());
                timeout.now = self.now + u64::from(run.remaining_ms);
                timeout.game.tick(&timeout.at, timeout.now).unwrap();
                assert_eq!(timeout.run(HUNT).phase, Type8Phase::LevelComplete);
                assert_eq!(counts(&timeout.game, q.id)[index], 0);
                timeout.send(movie("OnNextLevelMsg")).unwrap();
                assert_eq!(counts(&timeout.game, q.id)[index], 10);
                assert_eq!(timeout.run(HUNT).phase, Type8Phase::Won);
            }
            for _ in 0..500 {
                if run.phase == Type8Phase::LevelComplete { break; }
                assert_eq!(run.phase, Type8Phase::Playing);
                if let Some(idle) = board.idle(&run) {
                    self.send(type8_payload(id, &idle)).unwrap();
                }
                run = self.make_move(&board, &run, &board.action(&run, None, false));
                let progress = counts(&self.game, q.id);
                let cleared = u32::from(run.phase == Type8Phase::LevelComplete);
                match q.id {
                    3955846 => assert_eq!(progress[index], 0, "bowls settle only on a normal end"),
                    3953274 | 3958524 => assert_eq!(progress[index], level as u32 - 1 + cleared),
                    3953370 => {
                        assert_eq!(progress[index], 1);
                        assert_eq!(progress[index + 1], level as u32 - 1 + cleared);
                    }
                    _ => assert_eq!(progress[index], 0, "the site needs a finished run"),
                }
            }
            assert_eq!(run.phase, Type8Phase::LevelComplete);
            println!("quest {}: dig {game} level {level}, bins {:?}", q.id, run.collected);
            let earned = counts(&self.game, q.id);
            self.send(movie("FRServer_ScoreSet\t999999")).unwrap();
            assert_eq!(counts(&self.game, q.id), earned);
            if q.id == 3955846 && level == 1 {
                let mut quit = self.game.clone();
                quit.handle_in_world(&type8_frame(6, id), &self.at, self.now + 1).unwrap();
                assert_eq!(counts(&quit, q.id)[index], 0, "cancel discards banked bowls");
            }
            if game == 57 && level == levels && level < 5 {
                self.send(type8_frame(6, id)).unwrap();
                assert_eq!(counts(&self.game, q.id), earned, "leaving cannot credit another level");
                return;
            }
            self.send(movie("OnNextLevelMsg")).unwrap();
        }
        self.send(movie("FRServer_GameOver")).unwrap();
        self.send(vec![26, 0, 42, 0]).unwrap();
        assert_eq!(counts(&self.game, q.id)[index], goal["count"].as_u64().unwrap() as u32);
    }
}
