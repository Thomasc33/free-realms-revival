//! Soccer quest trials with the shipped two halves, keepers and field AI.
//! Chase loose balls, tackle the opposing carrier and shoot across the keeper.
use super::*;
use osfr_tools::{
    soccer::{self, SoccerPacket},
    soccer_entry::{Content, Game},
    soccer_match::{MatchPhase, STEAL_TACKLE},
    soccer_service::wire_from_inner,
};
use std::sync::LazyLock;

#[path = "../support/soccer_play.rs"]
mod play;

static CONTENT: LazyLock<Content> =
    LazyLock::new(|| Content::load(&content_dir().join("soccer.json")).unwrap());

pub(super) fn row(step: &serde_json::Value) -> Option<&'static Game> {
    CONTENT.game(step.get("minigame_id")?.as_u64()? as u32)
}

#[test]
fn soccer_matches_reach_their_own_end_screen_and_pay_once() {
    // Close must zone back through the opening world's encounter engine.
    let fixture = Fixture::new();
    fixture.copy_content("soccer.json");
    assert!(CONTENT.config().bot_ai);
    check_routes(fixture, "soccer", |steps| {
        steps.iter().any(|o| o["kind"] == "finish_minigame")
            && steps.iter().all(|o| o["kind"] == "talk_to_npc" || row(o).is_some())
    });
}

fn action(state: u8, counter: u32, direction: [f32; 4]) -> Vec<u8> {
    soccer::encode_inner(&SoccerPacket::UpdatePlayerState {
        player: CHARACTER,
        state,
        aux: 255,
        state_counter: counter,
        vectors: [direction, [0.0; 4], [0.0; 4]],
    })
}

impl Client {
    pub(super) fn play_soccer(&mut self, quest: u32, index: usize, game: &Game) {
        // With two soccer quests open, the journal's choice decides which one the match is for.
        self.send([&[47, 0, 12][..], &quest.to_le_bytes()].concat()).unwrap();
        // Enter by the listed arena, never by a quest-only game id.
        let entry = CONTENT.games().iter().find(|g| !g.quest_only && g.arena == game.arena).unwrap();
        static FILE: LazyLock<serde_json::Value> =
            LazyLock::new(|| read_json(&content_dir().join("soccer.json")));
        let arena = &FILE["arenas"][game.arena.as_deref().unwrap()];
        let config = CONTENT.config();
        let mut centre = config.kickoff_spawn;
        centre[0] += arena["delta"][0].as_f64().unwrap() as f32;
        centre[2] += arena["delta"][1].as_f64().unwrap() as f32;
        play::enter_match(&mut self.game, &self.at, entry.id, self.now);
        self.now += 200;
        let mut position = centre;
        let mut ball = centre;
        let mut holder = None;
        let mut sign = -1.0;
        let mut players = BTreeMap::new();
        let mut next_tackle = 0;
        let mut next_juke = 0;
        let mut shots = 0;
        let mut flank = 1.0;
        self.game.handle_in_world(&play::position(CHARACTER, centre), &self.at, self.now).unwrap();
        for frame in 1..=2400 {
            self.now += 250;
            let tick = self.game.tick(&self.at, self.now).unwrap();
            if let Some(end) = tick.replies.iter().find(|p| p.starts_with(&[39, 0, 18])) {
                let [home, away] = self.game.soccer_score().unwrap();
                println!("quest {quest} game {}: {home}-{away}, {shots} player shots", game.id);
                assert_eq!(end[11..15], game.id.to_le_bytes());
                assert!(home > away && game.counts(away) && end[15] == 1, "quest {quest}");
                assert_eq!(npc_quest_chain::counts(&self.game, quest)[index], 1);
                assert!(self.send(vec![26, 0, 42, 0]).unwrap().scene_zoning.is_some());
                assert!(!self.game.is_soccer_active());
                return;
            }
            for packet in &tick.replies {
                if !matches!(packet.as_slice(), [76, 0, 1 | 4 | 5 | 11 | 12, 0, ..]) {
                    continue;
                }
                match soccer::decode(&wire_from_inner(packet).unwrap()).unwrap().packet {
                    SoccerPacket::UpdatePlayerPos { player, position, .. } => {
                        players.insert(player, position);
                    }
                    SoccerPacket::AcquireBall { holder: id, .. } => holder = Some(id),
                    SoccerPacket::FreeBall { position, .. } => {
                        holder = None;
                        ball = position;
                    }
                    SoccerPacket::UpdateSoccerBall { transform, .. } => {
                        ball = [transform[12], centre[1], transform[14]];
                        holder = None;
                    }
                    SoccerPacket::UpdateGameState { words } => {
                        sign = if words[1] == 0 { -1.0 } else { 1.0 };
                    }
                    _ => unreachable!(),
                }
            }
            if self.game.soccer_phase() != Some(MatchPhase::Running) {
                continue;
            }
            let carrying = holder == Some(CHARACTER);
            // Goal Stopper is a defensive assignment. Once ahead, keep the
            // ball wide, away from our goal, instead of forcing another shot.
            let [home, away] = self.game.soccer_score().unwrap();
            let defend = game.max_conceded.is_some() && home > away;
            let target = if carrying && defend {
                if flank * (position[2] - centre[2]) > config.bounds.half_z - 3.0 {
                    flank = -flank;
                }
                [centre[0] + sign * 9.0, centre[1], centre[2] + flank * (config.bounds.half_z - 1.0)]
            } else if carrying {
                [centre[0] + sign * 20.0, centre[1], centre[2] + 8.0]
            } else {
                holder.and_then(|id| players.get(&id)).copied().unwrap_or(ball)
            };
            let dx = target[0] - position[0];
            let dz = target[2] - position[2];
            let gap = dx.hypot(dz);
            if carrying && !defend && gap < 3.0 {
                let aim = [
                    centre[0] + sign * config.bounds.half_x - position[0],
                    0.0, centre[2] - 6.5 - position[2], 1.0,
                ];
                self.game.handle_in_world(&action(17, frame, aim), &self.at, self.now).unwrap();
                shots += 1;
                holder = None;
                continue;
            }
            if carrying && frame >= next_juke {
                self.game.handle_in_world(&action(5, frame, [0.0; 4]), &self.at, self.now).unwrap();
                next_juke = frame + 8;
            } else if !carrying && holder.is_some() && gap < 1.7 && frame >= next_tackle {
                let reply = self.game.handle_in_world(&action(STEAL_TACKLE, frame, [0.0; 4]), &self.at, self.now).unwrap();
                if reply.replies.iter().any(|p| p.starts_with(&[76, 0, 11, 0])) {
                    holder = Some(CHARACTER);
                }
                next_tackle = frame + 12;
            }
            // 8 m/s, the same sprint pace the field bots use.
            let fraction = 2.0 / gap.max(2.0);
            position[0] += dx * fraction;
            position[2] += dz * fraction;
            self.game.handle_in_world(&play::position(CHARACTER, position), &self.at, self.now).unwrap();
        }
        panic!("soccer never settled for quest {quest}");
    }
}
