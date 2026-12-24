//! Take the Games-window trip, cast from the real spawn and check the held-up
//! catch against inventory and quest counters, including fish of the wrong size.
use super::*;
use fishing_packets::{bite_ms, cast_at, fight_ms, hook_ms, landed_ms, lifecycle, reel, register};
use gateway_vendor::count_definition;
use npc_quest_chain::counts;
use osfr_tools::{
    activity_portal,
    fishing::{Handle, ServerPacket, Sub},
    fishing_service::FISHERMAN_PROFILE,
};
use serde_json::Value;
use std::sync::LazyLock;

const ROD: Handle = Handle { id: 17, seq: 1 };
struct Waters {
    // A catch can be native to more than one hole. Preserve the guide order.
    holes: BTreeMap<i32, u32>,
    games: BTreeMap<u32, (u32, i32)>,
    items: BTreeMap<u32, [i32; 4]>,
}

static WATERS: LazyLock<Waters> = LazyLock::new(|| {
    let root = content_dir();
    let rows = activity_portal::load_live(&root).unwrap();
    let guides = read_json(&root.join("fishing_spots.json"));
    let data = read_json(&root.join("fishing.json"));
    let mut games = BTreeMap::new();
    let mut holes = BTreeMap::new();
    let mut items = BTreeMap::new();
    for spot in guides["spots"].as_array().unwrap() {
        let game = spot["game_id"].as_u64().unwrap() as u32;
        let row = rows
            .iter()
            .find(|r| r.entry_type == 2 && r.content_id == game)
            .unwrap();
        games.insert(
            game,
            (row.id, spot["scene"]["zone_id"].as_i64().unwrap() as i32),
        );
        let area = data["areas"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["key"] == spot["area"])
            .unwrap();
        for key in ["fish", "junk"]
            .into_iter()
            .flat_map(|k| area[k].as_array().into_iter().flatten())
        {
            let fish = data["species"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["key"] == *key)
                .unwrap();
            let sizes: [i32; 4] =
                serde_json::from_value(guides["items"][key.as_str().unwrap()].clone()).unwrap();
            items.insert(fish["name_id"].as_u64().unwrap() as u32, sizes);
            for item in sizes.into_iter().filter(|&item| item > 0) {
                holes.entry(item).or_insert(game);
            }
        }
    }
    Waters {
        holes,
        games,
        items,
    }
});

fn alternatives(step: &Value) -> &[Value] {
    step["alternatives"]
        .as_array()
        .map_or(std::slice::from_ref(step), Vec::as_slice)
}

pub(super) fn hole(step: &Value) -> Option<u32> {
    if step["kind"] == "finish_minigame" {
        let game = step["minigame_id"].as_u64()? as u32;
        return WATERS.games.contains_key(&game).then_some(game);
    }
    let target = alternatives(step).first()?;
    if target["kind"] != "collect_item" {
        return None;
    }
    WATERS
        .holes
        .get(&(target["item_id"].as_i64()? as i32))
        .copied()
}

/// The lure that opens "So A-Luring": any one Guppie sells will do.
pub(super) fn lure(step: &Value) -> Option<i32> {
    let item = alternatives(step).first()?["item_id"].as_i64()? as i32;
    (68_152..=68_164).contains(&item).then_some(item)
}

pub(super) fn route(q: &RawQuest) -> bool {
    q.objectives.iter().any(|s| hole(s).is_some())
}

pub(super) fn train(state: &mut GameplayState, fixture: &Fixture) {
    // Lures are bought, not seeded.
    state.inventory.coins = 1_000;
    // Include level-20 species (Ferocious Fangler) without giving the player any fish.
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let profiles = state.profiles.as_mut().unwrap();
    profiles.unlocked.insert(FISHERMAN_PROFILE);
    profiles
        .experience
        .insert(FISHERMAN_PROFILE, curves[&FISHERMAN_PROFILE].xp_for(20));
}

#[test]
fn fishing_trips_pay_their_quests_only_for_the_requested_catches() {
    let fixture = gathering::fixture();
    for file in ["fishing_spots.json", "quest_nodes.json"] {
        fixture.copy_content(file);
    }
    std::fs::copy(
        content_dir()
            .with_file_name("release")
            .join("profiles.json"),
        fixture.path().join("profiles.json"),
    )
    .unwrap();
    check_records(fixture, "angling", route);
}

impl Client {
    fn cast_for_item(&mut self, timing: [u64; 4]) -> i32 {
        let cast = self.send(cast_at(ROD, self.at.position, 8.0)).unwrap();
        assert!(cast.replies.iter().any(|p| p.starts_with(&[138, 0, 18, 0])));
        let [bite, hook, pull, landed] = timing;
        let start = self.now;
        for delay in [bite, hook] {
            self.now = start + delay;
            self.game.tick(&self.at, self.now).unwrap();
        }
        let caught = self.send(reel(ROD)).unwrap();
        assert!(caught.changed, "no paid catch: {:?}", caught.replies);
        let reeled = self.now;
        self.game.tick(&self.at, reeled + pull).unwrap();
        self.now = reeled + landed;
        let banner = self.game.tick(&self.at, self.now).unwrap();
        let reply = banner
            .replies
            .iter()
            .find(|p| p.starts_with(&[138, 0, 14, 0]))
            .unwrap();
        let ServerPacket::Result { body } =
            ServerPacket::decode_known(Sub::Result, &reply[4..]).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(body.at_18, 5);
        WATERS.items[&body.at_20][body.at_3c as usize - 1]
    }

    pub(super) fn fish_for(&mut self, q: &RawQuest, i: usize, game: u32) {
        let step = &q.objectives[i];
        if q.id == 3070021 {
            assert_eq!((game, step["item_id"].as_i64()), (596, Some(68074)));
        } else if q.id == 3070038 {
            assert_eq!((game, step["item_id"].as_i64()), (600, Some(68003)));
            assert_eq!(step["quantity"], 6);
        }
        let total = step["count"]
            .as_u64()
            .or_else(|| step["quantity"].as_u64())
            .unwrap() as u32;
        let mut progress = counts(&self.game, q.id)[i];
        if progress == total {
            return;
        }
        let world = self.at.clone();
        let (row, zone) = WATERS.games[&game];
        let play = [&[167, 0, 1, 2][..], &row.to_le_bytes(), &[0; 4]].concat();
        let trip = self.send(play).unwrap();
        let scene = trip
            .scene_zoning
            .unwrap_or_else(|| panic!("quest {}: hole {game} refused: {:?}", q.id, trip.replies));
        assert_eq!(scene.id, zone);
        self.at = character_at_for(
            CHARACTER,
            zone as u32,
            scene.position[..3].try_into().unwrap(),
        );
        self.now += 1000;
        let loaded = self.game.initialize_world(&self.at, self.now).unwrap();
        let offer = loaded
            .replies
            .iter()
            .find(|p| p.starts_with(&[39, 0, 16]))
            .unwrap();
        assert_eq!(offer[11..15], game.to_le_bytes());
        let instance = i32::from_le_bytes(offer[3..7].try_into().unwrap());
        self.send(lifecycle(5, instance)).unwrap();
        let ready = self.send(register(ROD)).unwrap();
        assert!(ready.replies.iter().any(|p| p.starts_with(&[138, 0, 3, 0])));
        assert_eq!(
            counts(&self.game, q.id)[i],
            progress,
            "entering is not a catch"
        );
        let timing = [bite_ms(), hook_ms(), fight_ms(), landed_ms()];
        let mut held = BTreeMap::<i32, u32>::new();
        for stack in &self.game.inventory_state().items {
            *held.entry(stack.definition_id).or_default() += stack.count;
        }
        let mut attempts = 0;
        let mut soggy = 0;
        let mut last_credit = 0;
        while progress < total {
            attempts += 1;
            // Allow the same drought per requested fish. Better Bacon Bait asks
            // for eight rare larges, not eight of any size.
            assert!(
                attempts - last_credit <= 1500,
                "quest {}: hole {game} stuck at {progress}/{total} for {step}",
                q.id
            );
            let item = self.cast_for_item(timing);
            soggy += u32::from(item == 68002);
            let expected = held.entry(item).or_default();
            *expected += 1;
            assert_eq!(
                count_definition(self.game.inventory_state(), item),
                *expected,
                "banner item {item}"
            );
            if step["kind"] == "finish_minigame"
                || alternatives(step).iter().any(|a| a["item_id"] == item)
            {
                progress += 1;
                last_credit = attempts;
            }
            assert_eq!(
                counts(&self.game, q.id)[i],
                progress,
                "quest {} after item {item}",
                q.id
            );
        }
        if q.id == 3070038 {
            assert!(soggy > 0, "exercise the soggy catch refusal as well as the dry sticks");
            assert_eq!(counts(&self.game, q.id), [1, 6, 0, 0, 0]);
        }
        assert!(!self.send(reel(ROD)).unwrap().changed);
        let away = self
            .send(lifecycle(6, instance))
            .unwrap()
            .scene_zoning
            .unwrap();
        assert_eq!(away.position[..3], world.position);
        assert!(self.game.scene_return().is_none());
        self.at = world;
        self.now += 1000;
        self.game.initialize_world(&self.at, self.now).unwrap();
        println!(
            "quest {} step {}: hole {game}, {attempts} casts, {total} credited",
            q.id,
            i + 1
        );
    }
}
