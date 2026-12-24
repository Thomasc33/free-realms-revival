//! The Gloam invasion of Shrouded Glade, both sides and the last battle, then the Skullz line
//! of Sunstone Valley from Dorn's first request to the rescue. Each is played in order.
use super::*;
use npc_quest_chain::{counts, send};
use osfr_tools::encounter::{EncounterPhase, director::{self, entrances::Table, fight::{Fight, Side}}};
use std::sync::LazyLock;

static DOORS: LazyLock<Table> = LazyLock::new(|| Table::load(&content_dir()).unwrap().unwrap());
static FIGHTS: LazyLock<Vec<Fight>> = LazyLock::new(|| director::load_dir(&content_dir()).unwrap());

const GLADE: std::ops::RangeInclusive<u32> = 3_958_685..=3_958_709;
const FIRST: u32 = 3_958_670;
const LAST: u32 = 3_958_684;
pub(super) const LINE: std::ops::RangeInclusive<u32> = FIRST..=LAST;
const DORN: u64 = 9_500_000_668;
const GOLMIE: u64 = 9_500_000_821;

/// Fight ids per battle step; a field enemy's definition for a hunt outside.
pub(super) const ROUTES: &[(u32, &[u32])] = &[
    (3_958_672, &[14123]),
    (3_958_673, &[14124]),
    (3_958_674, &[14125]),
    (3_958_675, &[13078, 13078, 13078]),
    (3_958_676, &[13077]),
    (3_958_677, &[HUNTER]),
    (3_958_678, &[14126]),
    (3_958_679, &[14127]),
    (3_958_681, &[THUG]),
    (LAST, &[14128]),
    (3_958_690, &[14129]),
    (3_958_691, &[1_414_001]),
    (3_958_692, &[1_414_002]),
    (3_958_694, &[1_414_003, 1_414_003, 1_414_003]),
    (3_958_695, &[14130]),
    (3_958_700, &[1_414_008]),
    (3_958_702, &[14131]),
    (3_958_703, &[1_414_007]),
    (3_958_704, &[1_414_007]),
    (3_958_705, &[1_414_004]),
    (3_958_706, &[1_414_004, 1_414_005, 1_414_006]),
    (3_958_707, &[14132]),
    (3_958_709, &[14133]),
];
/// Quest-gated enemies of the invaded Glade.
pub(super) const GLOAMED: std::ops::RangeInclusive<u32> = 1_414_001..=1_414_009;
pub(super) const HUNTER: u32 = 930_017;
pub(super) const THUG: u32 = 1_307_660;

/// A level 20 Brawler who has done everything before `first`.
fn hero(fixture: &Fixture, first: u32) -> Client {
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[first]);
    seed_active_profile(&mut state, 43, &[]);
    quest_loadout::equip_weapon(&mut state, 43);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(43, curves[&43].xp_for(20));
    let (at, _) = book.giver(CHARACTER, book.records[&first].giver_npc_id).unwrap();
    Client::new(fixture.game(Some(state)), at)
}

fn world() -> Fixture {
    let fixture = battles::battle_fixture().with_bulk_quests();
    quest_battle::add_battles(&fixture);
    battles::add_combat_kits(&fixture);
    for name in ["quest_nodes.json", "field_kill_rewards.json"] {
        fixture.copy_content(name);
    }
    fixture
}

/// Play one quest from its giver, log in again, and report who of `cast` still stands.
fn play(fixture: &Fixture, client: &mut Client, id: u32, cast: &[u64]) -> Vec<bool> {
    let book = shipped();
    assert!(book.engine.is_enabled(id), "missing {id}");
    let quest = &book.records[&id];
    let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    client.at = at;
    play_route(client, quest, giver, &std::cell::OnceCell::new(), 1);
    client.game = fixture.reload_serialized(&client.game);
    assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    cast.iter().map(|&npc| {
        let (at, actor) = book.giver(CHARACTER, npc).unwrap();
        client.game.update_npc_visibility(&at).unwrap();
        client.game.npc_model(actor).is_some()
    }).collect()
}

#[test]
fn the_glade_invasion_runs_through_both_sides_to_the_last_battle() {
    const MERK: u64 = 9_500_006_008;
    const GUS: u64 = 9_500_000_687;
    let fixture = world();
    let mut client = hero(&fixture, *GLADE.start());
    for id in GLADE {
        let last = id == *GLADE.end();
        // Both camps are there for the invasion only.
        assert_eq!(play(&fixture, &mut client, id, &[MERK, GUS]), [!last, !last], "after {id}");
    }
}

#[test]
fn the_skullz_line_runs_from_dorn_to_the_rescue() {
    let fixture = world();
    let mut client = hero(&fixture, FIRST);
    for id in FIRST..=LAST {
        // Golmie is a captive from the duel to the rescue; Dorn does not stand up again.
        assert_eq!(play(&fixture, &mut client, id, &[GOLMIE, DORN]),
            [!(3_958_679..LAST).contains(&id), id != LAST], "after {id}");
    }
}

/// House Cleaning: until the gladiators are down, touching the traps does nothing.
#[test]
fn the_rumbledome_traps_open_after_the_gladiators() {
    const HOUSE_CLEANING: u32 = 3_958_678;
    let fixture = world();
    let mut client = hero(&fixture, HOUSE_CLEANING);
    let mut state = client.game.state();
    state.npc_quests.as_mut().unwrap().quests.insert(HOUSE_CLEANING,
        QuestProgress { status: QuestStatus::Active, counts: vec![1, 0, 0, 0] });
    client.game = fixture.game(Some(state));
    let door = DOORS.entrances.iter().find(|d| d.fight == Some(14126)).unwrap();
    let fight = FIGHTS.iter().find(|f| f.id == 14126).unwrap();
    let traps: Vec<_> = fight.roster.iter().enumerate().filter(|(_, a)| a.interact.is_some()).collect();
    assert_eq!(traps.len(), 4);
    client.at = character_at_for(CHARACTER, 0, door.at);
    client.game.initialize_world(&client.at, client.now).unwrap();
    let mut arena = quest_battle::enter(&mut client.game, &client.at, door.guid, HOUSE_CLEANING, &mut client.now);
    let mut fought = false;
    // Half a minute: the opening, then with the first gladiator on the sand.
    for round in 0..60 {
        let (n, trap) = traps[round % traps.len()];
        arena.position = trap.spot;
        client.now += 500;
        let tick = client.game.tick(&arena, client.now).unwrap();
        let touch = send(&mut client.game, &arena, &npc_interact(fight.guid(Some(n))), client.now);
        assert!(![tick, touch].iter().flat_map(|out| &out.replies).any(|p| p.starts_with(&[35, 0, 2, 0])
            && p[4..12] == fight.guid(None).to_le_bytes()), "the way out opened in round {round}");
        let run = client.game.state().encounter.unwrap().active.unwrap();
        assert_eq!(run.phase, EncounterPhase::Fighting, "round {round}");
        fought |= run.enemies.iter().any(|e| e.health > 0 && !e.dormant
            && fight.roster.iter().enumerate().any(|(n, a)| a.side == Side::Enemy && fight.guid(Some(n)) == e.guid));
    }
    assert!(fought, "no gladiator came");
}

impl Client {
    pub(super) fn story_battle(&mut self, quest: &RawQuest, i: usize, battle: u32) {
        let id = quest.id;
        let goal = &quest.objectives[i];
        let clear = goal["kind"] == "complete_dungeon";
        let needed = if clear { 1 } else { goal["count"].as_u64().unwrap() as u32 };
        let door = DOORS.entrances.iter().find(|d| d.fight == Some(battle)).unwrap();
        let fight = FIGHTS.iter().find(|f| f.id == battle).unwrap();
        for _ in 0..12 {
            if counts(&self.game, id)[i] == needed {
                return;
            }
            self.at = character_at_for(CHARACTER, 0, door.at);
            let mut arena = quest_battle::enter(&mut self.game, &self.at, door.guid, id, &mut self.now);
            let start = self.now;
            self.fight_to_the_door(&mut arena, fight);
            println!("quest {id}: {battle} took {} s", (self.now - start) / 1000);
            self.take_exit(&mut arena, fight);
            quest_battle::leave(&mut self.game, &arena, &mut self.now);
        }
        assert_eq!(counts(&self.game, id)[i], needed, "quest {id}: {battle}");
    }

    /// Fight whatever is near the charge, walk with it, touch what the goal asks for.
    fn fight_to_the_door(&mut self, arena: &mut CharacterState, fight: &Fight) {
        let far = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let slot = |guid: u64| fight.roster.iter().enumerate().find(|(n, _)| fight.guid(Some(*n)) == guid).unwrap().1;
        let mut charge = fight.roster.iter().enumerate().find(|(_, a)| a.key == "dorn")
            .map(|(n, a)| (fight.guid(Some(n)), a.spot));
        let door = fight.guid(None);
        let things: Vec<_> = fight.roster.iter().enumerate()
            .filter(|(_, a)| a.interact.as_ref().is_some_and(|i| i.single_use)).collect();
        let mut target = None;
        for round in 0..1500 {
            let run = self.game.state().encounter.unwrap().active.unwrap();
            assert_eq!(run.phase, EncounterPhase::Fighting, "battle {} lost in round {round}", fight.id);
            let mut out = Vec::new();
            // Escorts move by at most 250 ms of a tick, as on the live server.
            for _ in 0..3 {
                self.now += 233;
                out.push(self.game.tick(arena, self.now).unwrap());
            }
            let from = charge.map_or(arena.position, |c| c.1);
            let near = if fight.id == 14128 { 26.0 } else { f32::MAX };
            let next = run.enemies.iter()
                .filter(|e| e.health > 0 && !e.dormant && slot(e.guid).side == Side::Enemy && far(e.position, from) < near)
                .min_by_key(|e| (slot(e.guid).boss, far(e.position, from) as u32));
            if let Some(e) = next {
                arena.position = e.position;
                if target != Some(e.guid) {
                    out.push(send(&mut self.game, arena, &npc_interact(e.guid), self.now));
                    target = Some(e.guid);
                }
                out.push(send(&mut self.game, arena, &npc_select(e.guid, 103), self.now));
            } else if !things.is_empty() {
                let (n, thing) = things[round % things.len()];
                arena.position = thing.spot;
                out.push(send(&mut self.game, arena, &npc_interact(fight.guid(Some(n))), self.now));
            } else if let Some((_, at)) = charge {
                arena.position = at;
            }
            for p in out.iter().flat_map(|o| &o.replies) {
                if let Some((guid, at)) = &mut charge
                    && p.starts_with(&[125, 0]) && p[2..10] == guid.to_le_bytes()
                {
                    *at = [10, 14, 18].map(|a| f32::from_le_bytes(p[a..a + 4].try_into().unwrap()));
                }
                if p.starts_with(&[35, 0, 2, 0]) && p[4..12] == door.to_le_bytes() {
                    return;
                }
            }
        }
        panic!("battle {} never opened its door", fight.id);
    }
}
