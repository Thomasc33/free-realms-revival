//! T384: every enabled quest is offered by its own giver through the real NPC
//! menu, and no disabled quest is.
//!
//! The enabled set, the giver union and the titles come from the production
//! loader (`QuestEngine::from_split_content`), the giver's position from
//! `NpcInteraction::load` (the row the 26/8 range check reads) and the clicked
//! runtime actor from `world::NpcVisibility` (the 35/2 draw set and its
//! `content_key`). The raw records in `tests/support/quest_records.rs` only add
//! what the loader does not expose: prerequisite ids, the job/level gate and the
//! authored title id.
//!
//! Every offer goes through `Gameplay::handle_in_world` as a client sends it:
//! 26/8 interact (constructor `0x008b6bc0`), the menu's Talk row through 26/10
//! (`0x00a36f80`), then the 26/3 quest row through 26/6 (`0x009f5890`). The
//! reply is the 49/1 card (reader `0x00c7bb60`, body `0x00c7b7a0`, reward bundle
//! `0x008e7930`), decoded with the production reader. Another quest the giver
//! offers is accepted with 49/2 (`0x00a86400`) and a turn-in a Talk opens (49/13,
//! `0x00c7b990`) is finished with 49/14 (`0x00a864c0`), as a player would.
//! Goodbye is answered with the empty 26/4 EndDialog (client reader
//! `0x00aa0870`). No new wire.
//!
//! The save a quest needs is one a player reaches by playing: its whole
//! prerequisite chain completed and its job active at its `min_level` on the
//! local 100-XP rank curve. Loading a save costs seconds (`NpcVisibility::load`
//! dominates), so quests share one per (job, chain size), except that a
//! mutually exclusive quest (T465) gets its own: a quest inside
//! another's chain has a strictly smaller chain, so no shared save completes a
//! quest it must offer. A disabled prerequisite can only be the historical
//! completed entry `repair_counters` keeps; [`HISTORICAL_PREREQUISITE`] names the
//! enabled quest T314 already reports for that, and any other one fails.

#[path = "common/style_card_fixture.rs"]
mod style_card_fixture;
#[path = "enabled_quest_menu_offers/sunstone.rs"]
mod sunstone;
#[path = "enabled_quest_menu_offers/derby.rs"]
mod derby;
#[path = "support/derby_play.rs"]
mod derby_play;
#[path = "enabled_quest_menu_offers/racing.rs"]
mod racing;
#[path = "enabled_quest_menu_offers/battles.rs"]
mod battles;
#[path = "enabled_quest_menu_offers/boards.rs"]
mod boards;
#[path = "enabled_quest_menu_offers/defense.rs"]
mod defense;
#[path = "enabled_quest_menu_offers/chef.rs"]
mod chef;
#[path = "support/chess_bot.rs"]
mod chess_bot;
#[path = "enabled_quest_menu_offers/cards.rs"]
mod cards;
#[path = "enabled_quest_menu_offers/challenges.rs"]
mod challenges;
#[path = "common/gateway_vendor.rs"]
mod gateway_vendor;
#[path = "support/fishing_packets.rs"]
mod fishing_packets;
#[path = "enabled_quest_menu_offers/angling.rs"]
mod angling;
#[path = "enabled_quest_menu_offers/dummies.rs"]
mod dummies;
#[path = "enabled_quest_menu_offers/football.rs"]
mod football;
#[path = "common/forging_movie.rs"]
mod forging_movie;
#[path = "enabled_quest_menu_offers/forge.rs"]
mod forge;
#[path = "enabled_quest_menu_offers/gates.rs"]
mod gates;
#[path = "enabled_quest_menu_offers/gathering.rs"]
mod gathering;
#[path = "enabled_quest_menu_offers/music.rs"]
mod music;
#[path = "support/mining_quest_chain.rs"]
mod mining_quest_chain;
#[path = "common/smelting_movie.rs"]
mod smelting_movie;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/quest_battle.rs"]
mod quest_battle;
#[path = "support/quest_loadout.rs"]
mod quest_loadout;
#[path = "enabled_quest_menu_offers/skirmishes.rs"]
mod skirmishes;
#[path = "enabled_quest_menu_offers/snowmen.rs"]
mod snowmen;
#[path = "enabled_quest_menu_offers/story_lines.rs"]
mod story_lines;
#[path = "support/quest_marker_packets.rs"]
mod quest_marker_packets;
#[path = "support/quest_records.rs"]
mod quest_records;

use npc_quest_chain::{
    CHARACTER, Fixture, QUEST_CHOICE, TALK_LABEL, accept, assert_packet_changes_nothing,
    character_at_for, content_dir, dialogue_choice, menu_option, npc_interact, npc_select,
    pending_offer, quest_end_reply, quest_reply, quest_status, read_json, saved,
    seed_active_profile,
};
use osfr_tools::{
    character_store::CharacterState,
    content::{Job, VersionedFile},
    game_store,
    gameplay::{Gameplay, GameplayState, Outcome},
    npc_interaction::{
        NpcInteraction, QuestOfferPacket49_1, decode_dialogue_26_3, decode_quest_offer_49_1,
        goodbye_dialogue_choice, quest_dialogue_choice,
    },
    quest_engine::{CharacterEligibility, QuestEngine, QuestProgress, QuestStatus},
    world::NpcVisibility,
};
use quest_records::{RawQuest, read_quests};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

const OTHER: u64 = CHARACTER + 1;
const HEWEYS_ESCAPE: u32 = 3_030_010;
/// Enabled records on the T384 tree (tip `33200d2`). Fewer means content was
/// disabled or lost; the failure prints the new count.
const SHIPPED_ENABLED: usize = 50;
/// Enabled quests whose chain runs through a disabled record (`3020013`), so only a
/// historical save reaches their offer. T314 reports it (T729 enabled `3100019`, which
/// took `3100020` off the list); re-enabling or re-pointing the prerequisite is a content task.
const HISTORICAL_PREREQUISITE: [u32; 1] = [3_020_014];
/// The ordinary client requests the gate sends. A dev `realm` command
/// (offer, goto, place) is a 15/x chat request and never one of these.
const MENU_REQUESTS: [[u8; 4]; 5] = [
    [26, 0, 8, 0],
    [26, 0, 10, 0],
    [26, 0, 6, 0],
    [49, 0, 2, 0],
    [49, 0, 14, 0],
];
/// `NpcInteraction::build_options` lists Talk first, as menu option 1.
const TALK_OPTION: i32 = 1;
/// More Talks than any giver has quests.
const MAX_TALKS: usize = 16;

type Offer = (Vec<[u32; 5]>, QuestOfferPacket49_1);

/// The shipped catalogue through its production loaders, loaded once per run.
struct Shipped {
    engine: QuestEngine,
    records: BTreeMap<u32, RawQuest>,
    npcs: NpcInteraction,
    /// Content NPC key -> the runtime actor the client clicks, from every zone's
    /// draw set (regional rows are all drawn in the open world, zone 0).
    actors: BTreeMap<u64, u64>,
}

fn shipped() -> &'static Shipped {
    static SHIPPED: OnceLock<Shipped> = OnceLock::new();
    SHIPPED.get_or_init(|| {
        let root = content_dir();
        let visibility = NpcVisibility::load(&root).expect("the NPC draw set loads");
        let zones: BTreeSet<u32> = visibility.model_actors().map(|(zone, ..)| zone).collect();
        let mut actors = BTreeMap::new();
        for target in zones
            .into_iter()
            .flat_map(|zone| visibility.teleport_targets(zone))
        {
            if let Some(key) = visibility.content_key(target.guid) {
                actors.entry(key).or_insert(target.guid);
            }
        }
        Shipped {
            engine: QuestEngine::from_split_content(
                &root,
                CHARACTER,
                CharacterEligibility::default(),
                None,
            )
            .expect("the split quest catalogue loads"),
            records: read_quests(&root)
                .into_iter()
                .map(|quest| (quest.id, quest))
                .collect(),
            npcs: NpcInteraction::load(&root.join("npcs"), &root.join("stores.json"))
                .expect("NPC content loads"),
            actors,
        }
    })
}

/// One giver's walk inside a shared save.
struct Walk {
    giver: u64,
    /// The quests of the save this giver gives.
    targets: Vec<u32>,
    offers: Result<Vec<Offer>, String>,
}

#[derive(Default)]
struct Pass {
    walks: Vec<Walk>,
    /// Quests whose giver has no placed, drawable actor: no menu can offer them.
    unplaced: Vec<u32>,
    /// Disabled prerequisites seeded as historical entries, by quest.
    historical: BTreeMap<u32, Vec<u32>>,
}

impl Shipped {
    fn enabled(&self) -> Vec<u32> {
        self.records
            .keys()
            .copied()
            .filter(|id| self.engine.is_enabled(*id))
            .collect()
    }

    /// Where `character_id` stands to click `npc` (its content row), and the
    /// runtime actor it clicks.
    fn giver(&self, character_id: u64, npc: u64) -> Option<(CharacterState, u64)> {
        let (zone, position) = self.npcs.location(npc)?;
        Some((
            character_at_for(character_id, zone, position),
            *self.actors.get(&npc)?,
        ))
    }

    /// The authored title id the 26/3 row and the 49/1 card carry.
    fn title(&self, quest: u32) -> u32 {
        u32::try_from(self.records[&quest].title_string_id).unwrap_or(0)
    }

    /// Every quest that must be completed before `quest`, transitively. The
    /// loader already refused unknown prerequisite ids.
    fn chain(&self, quest: u32) -> BTreeSet<u32> {
        let mut chain = BTreeSet::new();
        let mut open = self.records[&quest].prerequisite_quest_ids.clone();
        while let Some(id) = open.pop() {
            if chain.insert(id) {
                open.extend(&self.records[&id].prerequisite_quest_ids);
            }
        }
        chain
    }

    /// `base` after completing every chain of `quests` (one job), with that job
    /// active at their highest level. Also returns the disabled (historical)
    /// prerequisites it seeded, by quest.
    fn eligible(
        &self,
        base: &GameplayState,
        quests: &[u32],
    ) -> (GameplayState, BTreeMap<u32, Vec<u32>>) {
        let mut state = base.clone();
        let mut historical = BTreeMap::new();
        let saved = state
            .npc_quests
            .as_mut()
            .expect("the fixture binds the quest catalogue");
        for &quest in quests {
            let chain = self.chain(quest);
            let disabled: Vec<u32> = chain
                .iter()
                .copied()
                .filter(|id| !self.engine.is_enabled(*id))
                .collect();
            if !disabled.is_empty() {
                historical.insert(quest, disabled);
            }
            for id in chain {
                // Empty counters: `repair_counters` fills an enabled quest's to
                // its required counts and keeps a disabled one as historical.
                saved.quests.insert(
                    id,
                    QuestProgress {
                        status: QuestStatus::Completed,
                        counts: Vec::new(),
                    },
                );
            }
            // QF: a quest that needs another finished N times (Halloween Fanatic) gets the count.
            for (other, times) in self.engine.completions_needed(quest) {
                let repeat = osfr_tools::quest_engine::QuestRepeat { last: 0, times };
                saved.repeats.insert(other, repeat);
            }
        }
        if let Some(job) = self.records[&quests[0]].job {
            seed_active_profile(&mut state, job, &[]);
        } else if quests.iter().any(|id| matches!(*id, 3958570 | 3958590 | 3958593)) {
            seed_active_profile(&mut state, 43, &[]);
        }
        if let Some(level) = quests
            .iter()
            .filter_map(|quest| self.records[quest].min_level)
            .max()
        {
            let profiles = state.profiles.as_mut().expect("the fixture has profiles");
            // `Profiles::rank`: 1 + XP / 100.
            profiles
                .experience
                .insert(profiles.active, level.saturating_sub(1) * 100);
        }
        (state, historical)
    }

    /// An offer from `giver`'s menu names one of its own enabled quests, with
    /// that quest's authored title on the 26/3 row and on the 49/1 card.
    fn check_offer(&self, giver: u64, (rows, offer): &Offer) -> Result<(), String> {
        let quest = offer.quest_id;
        if !self.engine.is_enabled(quest) {
            return Err(format!("offered disabled quest {quest}"));
        }
        if !self.engine.quest_ids_for_giver(giver).any(|id| id == quest) {
            return Err(format!("offered quest {quest}, which it does not give"));
        }
        let title = self.title(quest);
        let choice = matches!(quest, 3953323 | 3953324) && rows.as_slice() == chef::gumbo_choices();
        if (!choice && rows.first() != Some(&quest_dialogue_choice(title))) || offer.name_string_id != title {
            return Err(format!(
                "quest {quest}: 26/3 row {:?} and 49/1 title {} are not its title {title}",
                rows.first(),
                offer.name_string_id
            ));
        }
        Ok(())
    }

    /// One save per (job, chain size) of `quests`; in each, walk to every giver
    /// of those quests and take every offer its menu makes. A live event (T418,
    /// the scavenger hunt) is offered only while an admin has it open, so every
    /// walk runs with all of them open. Taking one mutually exclusive quest
    /// (T465) closes the others, so each of them gets a save of its own.
    fn visit_layers(
        &self,
        fixture: &Fixture,
        quests: &[u32],
        through_payout: bool,
        mut visit: impl FnMut(&Gameplay, &[u32]),
    ) -> BTreeMap<u32, Vec<u32>> {
        let base = fixture.game(None).state();
        let live = fixture.open_live_events(self.engine.live_events().keys().copied());
        // A calendar event's quests are offered only while it runs: run every event by hand,
        // so the walk does not depend on the day it is run.
        let calendar = osfr_tools::event_calendar::EventCalendar::load(&content_dir()).unwrap();
        for key in calendar.keys() {
            let on = Some(osfr_tools::event_calendar::Mode::On);
            osfr_tools::event_calendar::write_override(&live, key, on).unwrap();
        }
        let mut layers = BTreeMap::<_, Vec<u32>>::new();
        for &quest in quests {
            let record = &self.records[&quest];
            let exclusive = (!record.excludes_quest_ids.is_empty()).then_some(quest);
            // A referral can pay XP without gating its offer on that job. Keep
            // trained recipients apart from players still awaiting introductions.
            let mut learned = BTreeSet::<i32>::new();
            if through_payout && record.job.is_none() {
                // Urgent Missive doesn't require Postman to accept, but its mail
                // round requires the profile to be trained before pressing Go.
                learned.extend(record.objectives.iter().filter_map(challenges::course)
                    .map(|row| row.profile).filter(|&job| job != 0));
                for reward in &record.rewards {
                    for job in reward["job_xp"].as_object().into_iter().flat_map(|xp| xp.keys()) {
                        learned.insert(job.parse().unwrap());
                    }
                }
            }
            let key = (record.job, self.chain(quest).len(), exclusive, learned);
            layers.entry(key).or_default().push(quest);
        }
        let mut history = BTreeMap::new();
        for ((job, _, _, learned), layer) in &layers {
            let (mut state, historical) = self.eligible(&base, layer);
            state.profiles.as_mut().unwrap().unlocked.extend(learned);
            if through_payout {
                gathering::train(&mut state, layer.iter().map(|id| &self.records[id]), fixture);
                forge::prepare(&mut state, layer.iter().map(|id| &self.records[id]), fixture);
                chef::prepare(&mut state, layer.iter().map(|id| &self.records[id]), fixture);
                if layer.iter().any(|id| angling::route(&self.records[id])) {
                    angling::train(&mut state, fixture);
                }
            }
            if through_payout && layer.iter().any(|q| {
                self.records[q].objectives.iter().any(|o| o["kind"] == "use_item")
            }) {
                // Buy quest supplies through the seasonal shop, not a seeded bag.
                state.inventory.coins = 1_000;
            }
            let battle = through_payout && layer.iter().any(|id| battles::route(*id).is_some());
            if battle || (through_payout && layer.iter().any(|q| {
                self.records[q].objectives.iter().any(|o| o["kind"] == "defeat")
            })) {
                let profile = job.unwrap_or(43);
                seed_active_profile(&mut state, profile, &[]);
                if layer.contains(&3090015) {
                    quest_loadout::equip_weapon_id(&mut state, profile, 75070); // Wound + Vitamins
                } else if layer.contains(&3150014) {
                    quest_loadout::equip_weapon_id(&mut state, profile, 75142); // Level 20 Power Slash + Quake
                } else {
                    quest_loadout::equip_weapon(&mut state, profile);
                }
                // Full battle runs check credit, not minimum-level balance.
                if battle {
                    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
                    state.profiles.as_mut().unwrap().experience.insert(profile, curves[&profile].xp_for(20));
                }
            }
            history.extend(historical);
            // The layer's save is loaded once: `Gameplay::load` costs seconds (`NpcVisibility::load`),
            // and it ran once per giver, which made this the gate's slowest test (890 s at 759 live
            // quests). Each giver gets a clone, the same fresh client a reload gave.
            let mut layer_game = fixture.game(Some(state));
            layer_game.set_event_clock(Some(gates::OPEN_MS));
            layer_game.set_world_dir(Some(live.clone())).unwrap();
            visit(&layer_game, layer);
        }
        history
    }

    fn walk_layers(&self, fixture: &Fixture, quests: &[u32]) -> Pass {
        let mut pass = Pass::default();
        pass.historical = self.visit_layers(fixture, quests, false, |layer_game, layer| {
            let mut givers = BTreeMap::<u64, Vec<u32>>::new();
            for &quest in layer {
                let giver = self.records[&quest].giver_npc_id;
                givers.entry(giver).or_default().push(quest);
            }
            for (giver, targets) in givers {
                let Some((at, actor)) = self.giver(CHARACTER, giver) else {
                    pass.unplaced.extend(targets);
                    continue;
                };
                // A fresh client per giver: one walking every giver accepts every offer and,
                // with enough root quests, reaches the active-quest limit (`quest_engine.rs`
                // `active_limit`), so the last givers offered nothing (the giver-pinned quest batch).
                let mut client = Client::new(layer_game.clone(), at);
                let offers = client.walk_for(actor, None, targets.contains(&3953324));
                pass.walks.push(Walk {
                    giver,
                    targets,
                    offers,
                });
            }
        });
        pass
    }

    /// The first enabled quest a fresh character may take (no chain, job or
    /// level), offered through its giver's menu with the fixture's own save.
    fn root_offer(&self, fixture: &Fixture) -> (Client, u32, u64) {
        let quest = self
            .enabled()
            .into_iter()
            .find(|quest| {
                let record = &self.records[quest];
                record.prerequisite_quest_ids.is_empty()
                    && record.job.is_none()
                    && record.min_level.is_none()
            })
            .expect("an enabled root quest");
        let giver = self.records[&quest].giver_npc_id;
        let (at, actor) = self.giver(CHARACTER, giver).expect("a placed giver");
        let mut client = Client::new(fixture.game(None), at);
        let offers = client
            .walk(actor, Some(quest))
            .unwrap_or_else(|error| panic!("quest {quest}: {error}"));
        for offer in &offers {
            self.check_offer(giver, offer)
                .unwrap_or_else(|error| panic!("giver {giver}: {error}"));
        }
        (client, quest, actor)
    }
}

/// What one Talk and its 26/3 quest row produced.
enum Step {
    Offer(Offer),
    TurnIn(u32),
    Nothing,
}

/// One character's session. Every request goes through
/// `Gameplay::handle_in_world` and is kept for the dev-command scan.
struct Client {
    game: Gameplay,
    at: CharacterState,
    now: u64,
    sent: Vec<Vec<u8>>,
}

impl Client {
    fn new(game: Gameplay, at: CharacterState) -> Self {
        Self {
            game,
            at,
            now: 1_000,
            sent: Vec::new(),
        }
    }

    fn send(&mut self, packet: Vec<u8>) -> std::io::Result<Outcome> {
        self.now += 10;
        let out = self.game.handle_in_world(&packet, &self.at, self.now);
        self.sent.push(packet);
        out
    }

    /// 26/8, the menu's Talk row (26/10), then dialogue row `row` (26/6).
    /// Returns the 26/3 rows shown and the reply to the chosen row.
    fn talk(&mut self, actor: u64, row: i32) -> Result<(Vec<[u32; 5]>, Outcome), String> {
        let menu = self
            .send(npc_interact(actor))
            .map_err(|error| format!("26/8 refused: {error}"))?;
        let talk = menu_option(&menu, TALK_LABEL);
        let shown = self
            .send(npc_select(actor, talk))
            .map_err(|error| format!("Talk refused: {error}"))?;
        let rows = shown
            .replies
            .iter()
            .find(|packet| packet.starts_with(&[26, 0, 3, 0]))
            .and_then(|packet| decode_dialogue_26_3(packet).ok())
            .ok_or("Talk opened no 26/3 dialogue")?
            .choices;
        let row = if row == 302 && rows != chef::gumbo_choices() { QUEST_CHOICE } else { row };
        let reply = self
            .send(dialogue_choice(row))
            .map_err(|error| format!("26/6 refused: {error}"))?;
        Ok((rows, reply))
    }

    fn step(&mut self, actor: u64) -> Result<Step, String> {
        self.step_for(actor, QUEST_CHOICE)
    }

    fn step_for(&mut self, actor: u64, response: i32) -> Result<Step, String> {
        let (rows, reply) = self.talk(actor, response)?;
        let mut offers = reply
            .replies
            .iter()
            .filter(|packet| packet.starts_with(&[49, 0, 1, 0]))
            .map(|packet| decode_quest_offer_49_1(packet))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("a 49/1 does not decode: {error:?}"))?;
        if offers.len() > 1 {
            return Err(format!("one Talk sent {} offers", offers.len()));
        }
        if let Some(offer) = offers.pop() {
            return Ok(Step::Offer((rows, offer)));
        }
        // 49/13: quest id at 14..18 (`0x00c7b990`).
        Ok(reply
            .replies
            .iter()
            .find(|packet| packet.starts_with(&[49, 0, 13, 0]) && packet.len() >= 18)
            .map_or(Step::Nothing, |end| {
                Step::TurnIn(u32::from_le_bytes(end[14..18].try_into().unwrap()))
            }))
    }

    /// Talk to `actor` until it offers `target` (with `None`, until it offers
    /// nothing more), accepting every other offer and finishing every turn-in
    /// it opens. Returns the offers in order; with a target, the last is its.
    fn walk(&mut self, actor: u64, target: Option<u32>) -> Result<Vec<Offer>, String> {
        self.walk_for(actor, target, target == Some(3953324))
    }

    fn walk_for(&mut self, actor: u64, target: Option<u32>, harvest: bool) -> Result<Vec<Offer>, String> {
        let mut offers = Vec::new();
        for _ in 0..MAX_TALKS {
            // An accepted quest can turn its own giver into the door of its first battle.
            if target.is_none() && !offers.is_empty() && self.send(npc_interact(actor))
                .is_ok_and(|out| !out.replies.iter().any(|p| p.starts_with(&[26, 0, 9, 0])))
            {
                return Ok(offers);
            }
            match if harvest { self.step_for(actor, 302) } else { self.step(actor) }? {
                Step::Offer(offer) => {
                    let id = offer.1.quest_id;
                    offers.push(offer);
                    if Some(id) == target {
                        return Ok(offers);
                    }
                    let accepted = self
                        .send(quest_reply(id, true))
                        .map_err(|error| format!("accepting {id} failed: {error}"))?;
                    if !accepted.changed {
                        return Err(format!("the offer of {id} could not be accepted"));
                    }
                }
                Step::TurnIn(id) => {
                    self.send(quest_end_reply(id))
                        .map_err(|error| format!("turning in {id} failed: {error}"))?;
                }
                Step::Nothing if target.is_none() => return Ok(offers),
                Step::Nothing => {
                    let ids: Vec<u32> = offers.iter().map(|offer| offer.1.quest_id).collect();
                    return Err(format!("the menu stopped offering after {ids:?}"));
                }
            }
        }
        Err(format!("still offering after {MAX_TALKS} Talks"))
    }

    /// The ordinary Talk sequence from `from`, opened by `interact`, offers
    /// nothing and leaves the state and the save bytes equal. Refused requests
    /// are expected; whatever is accepted must not reach a 49/1.
    fn assert_offers_nothing(
        &mut self,
        from: &CharacterState,
        interact: Vec<u8>,
        actor: u64,
        label: &str,
    ) {
        let before = (self.game.state(), saved(&self.game));
        let home = std::mem::replace(&mut self.at, from.clone());
        let mut replies = Vec::new();
        for packet in [
            interact,
            npc_select(actor, TALK_OPTION),
            dialogue_choice(QUEST_CHOICE),
        ] {
            if let Ok(out) = self.send(packet) {
                replies.extend(out.replies);
            }
        }
        self.at = home;
        assert!(
            !replies
                .iter()
                .any(|packet| packet.starts_with(&[49, 0, 1, 0])),
            "{label} offered a quest"
        );
        assert_eq!(self.game.state(), before.0, "{label} changed the state");
        assert_eq!(saved(&self.game), before.1, "{label} changed the save");
    }
}

#[test]
fn dialogue_quests_reach_their_own_end_screen_and_pay_once() {
    check_routes(Fixture::new(), "dialogue", |steps| {
        steps.iter().all(|o| o["kind"] == "talk_to_npc")
    });
}

#[test]
fn travel_and_pickup_quests_reach_their_own_end_screen_and_pay_once() {
    // The opening tutorial also listens to player movement; it must not pay
    // unrelated rewards while these independent regional routes are walked.
    let fixture = Fixture::minimal(CHARACTER);
    fixture.copy_content("quest_nodes.json");
    check_records(fixture, "pickup and travel", |quest| {
        let steps = &quest.objectives;
        !matches!(quest.id, sunstone::HARLEY | sunstone::MITCH | 3_958_653)
            && battles::route(quest.id).is_none() && steps.iter().any(|o| o["kind"] != "talk_to_npc")
            && steps.iter().all(|o| matches!(
                o["kind"].as_str(), Some("visit_position" | "emote_at" | "trick_or_treat" | "collect_node" | "talk_to_npc")
            ))
    });
}

#[test]
fn noggle_installations_persist_individually_in_either_order() {
    use npc_quest_chain::{counts, pick, pickups};
    let fixture = Fixture::minimal(CHARACTER).with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let base = fixture.game(None).state();
    for id in [3958661, 3958662] {
        let quest = &book.records[&id];
        let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        let (save, _) = book.eligible(&base, &[id]);
        let mut client = Client::new(fixture.game(Some(save)), at);
        client.walk(giver, Some(id)).unwrap();
        client.send(quest_reply(id, true)).unwrap();
        let pad = |index: usize| pickups(quest.objectives[index]["node_type"].as_str().unwrap()).pop().unwrap();
        let east = pad(1);
        pick(&mut client.game, CHARACTER, &east, &mut client.now);
        assert_eq!(counts(&client.game, id), [0, 1, 0]);
        client.game = fixture.reload_serialized(&client.game);
        client.now += 60_000;
        pick(&mut client.game, CHARACTER, &east, &mut client.now);
        assert_eq!(counts(&client.game, id), [0, 1, 0], "same pad after reload");
        pick(&mut client.game, CHARACTER, &pad(0), &mut client.now);
        assert_eq!(counts(&client.game, id), [1, 1, 0]);
    }
}

#[test]
fn bilter_investigates_the_cage_and_zoo_before_the_level_fifteen_referral() {
    use npc_quest_chain::{counts, pending_turnin, talk};
    let fixture = gathering::fixture().with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3010021]);
    seed_active_profile(&mut state, 35, &[osfr_tools::harvesting::CHEF_PROFILE_ID]);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    state.profiles.as_mut().unwrap().experience.insert(35, curves[&35].xp_for(10));
    let (at, bilter) = book.giver(CHARACTER, 9_000_000_029).unwrap();
    let mut client = Client::new(fixture.game(Some(state)), at.clone());
    let nodes = std::cell::OnceCell::new();
    for (id, piece) in [(3010021, 75760), (3010022, 75756), (3010023, 75198)] {
        let quest = &book.records[&id];
        let (start, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
        client.at = start;
        let owned = |c: &Client| gateway_vendor::count_definition(c.game.inventory_state(), piece);
        let before = owned(&client);
        assert_eq!(client.game.npc_model(9_500_002_005), None);
        play_route(&mut client, quest, giver, &nodes, 1);
        client.game = fixture.reload_serialized(&client.game);
        assert_eq!(owned(&client), before + 1);
        assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    }
    // kf6MdJ9dguw 68s: Eddie checked, level 15 still open.
    client.at = at.clone();
    client.walk(bilter, Some(3010024)).unwrap();
    client.send(quest_reply(3010024, true)).unwrap();
    let (town, eddie) = book.giver(CHARACTER, 9_500_000_245).unwrap();
    talk(&mut client.game, &town, eddie, client.now + 10);
    client.game = fixture.reload_serialized(&client.game);
    talk(&mut client.game, &at, bilter, client.now + 20);
    assert_eq!(counts(&client.game, 3010024), [0, 1, 0]);
    assert_eq!(pending_turnin(&client.game), None);
    client.now += 100;
    client.cross_rank_gate(3010024, 0, &book.records[&3010024].objectives[0]);
    talk(&mut client.game, &at, bilter, client.now + 10);
    assert_eq!(pending_turnin(&client.game), Some(3010024));
}

#[test]
fn miles_keeps_the_bundle_reply_visible_even_when_he_can_offer_bears() {
    use npc_quest_chain::{counts, dialogue_body, seed_quest, talk};
    let fixture = gathering::fixture().with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let (at, miles) = book.giver(CHARACTER, 9_000_000_156).unwrap();
    let (mut state, _) = book.eligible(&fixture.game(None).state(), &[3010023]);
    seed_quest(&mut state, 3010023, QuestStatus::Active, &[3, 3, 3, 0, 0]);
    for (item, count) in [(2884, 3), (2882, 3), (2880, 2)] {
        quest_loadout::give_item(&mut state, item, count);
    }
    let mut game = fixture.game(Some(state));
    game.open_quests_directly();
    let before = game.inventory_state().clone();
    assert_eq!(dialogue_body(&talk(&mut game, &at, miles, 1000)), 78413);
    assert_eq!(game.inventory_state(), &before);
    assert_eq!(counts(&game, 3010023), [3, 3, 3, 0, 0]);
    assert_eq!(pending_offer(&game), None);
    let mut state = game.state();
    quest_loadout::give_item(&mut state, 2880, 1);
    let mut game = fixture.game(Some(state.clone()));
    game.open_quests_directly();
    assert_eq!(dialogue_body(&talk(&mut game, &at, miles, 1100)), 90280);
    assert_eq!(counts(&game, 3010023), [3, 3, 3, 1, 0]);
    assert_eq!(pending_offer(&game), None);
    talk(&mut game, &at, miles, 1200);
    assert_eq!(pending_offer(&game), Some(3951129));

    // Another completed errand must still open its own turn-in, not an offer.
    seed_quest(&mut state, 3951129, QuestStatus::Active, &[5, 0]);
    let mut game = fixture.game(Some(state));
    game.open_quests_directly();
    talk(&mut game, &at, miles, 1300);
    assert_eq!(npc_quest_chain::pending_turnin(&game), Some(3951129));
    assert_eq!(counts(&game, 3010023), [3, 3, 3, 1, 0]);
}

#[test]
fn noggle_recognises_sunstone_mined_before_acceptance_and_leaves_it_in_the_bag() {
    let id = 3958663;
    let fixture = gathering::fixture().with_bulk_quests();
    fixture.copy_content("mining_nodes.json");
    std::fs::copy(
        content_dir().with_file_name("release").join("item-table-supplement.json"),
        fixture.path().join("item-table-supplement.json"),
    ).unwrap();
    let book = shipped();
    let quest = &book.records[&id];
    let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    let (mut save, _) = book.eligible(&fixture.game(None).state(), &[id]);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let miner = osfr_tools::mining::MINER_PROFILE_ID;
    seed_active_profile(&mut save, 43, &[miner]);
    for job in [43, miner] {
        save.profiles.as_mut().unwrap().experience.insert(job, curves[&job].xp_for(20));
    }
    let mut client = Client::new(fixture.game(Some(save)), at.clone());
    client.play_board(335, 0, Some(910227));
    let stones = gateway_vendor::count_definition(client.game.inventory_state(), 910227);
    assert!(stones > 0);
    client.at = at;
    client.send(npc_quest_chain::select_job(43)).unwrap();
    client.walk(giver, Some(id)).unwrap();
    client.send(quest_reply(id, true)).unwrap();
    assert_eq!(npc_quest_chain::counts(&client.game, id), [1, 0]);
    client.game = fixture.reload_serialized(&client.game);
    assert_eq!(npc_quest_chain::counts(&client.game, id), [1, 0]);
    npc_quest_chain::talk(&mut client.game, &client.at, giver, client.now + 50);
    npc_quest_chain::release_end_screen(&mut client.game, &client.at, id, giver,
        quest.end_text_string_id, client.now + 60);
    client.now += 100;
    client.send(quest_end_reply(id)).unwrap();
    assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
    assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), 910227), stones);
    assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), 910230), 1);
}

#[test]
fn lost_kittens_wait_for_each_return_to_gooplemoop_across_reconnect_and_abandon() {
    use npc_quest_chain::{counts, pick, pickups, quest_abandon, removed, talk};
    const QUEST: u32 = 3_955_860;
    let fixture = Fixture::minimal(CHARACTER).with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let quest = &book.records[&QUEST];
    let (at, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    let mut client = Client::new(fixture.game(None), at.clone());
    let kittens: Vec<_> = quest.objectives.iter().step_by(2).map(|o| {
        let mut sites = pickups(o["node_type"].as_str().unwrap());
        assert_eq!(sites.len(), 1);
        sites.pop().unwrap()
    }).collect();
    let visible = |game: &Gameplay, stage: Option<usize>| {
        for (i, kitten) in kittens.iter().enumerate() {
            assert_eq!(game.npc_model(kitten.guid).is_some(), Some(i) == stage);
            assert_eq!(kitten.model_id, 50);
            assert_eq!(kitten.presentation.name_id, Some(if i == 4 { 47378 } else { 45160 }));
        }
    };
    visible(&client.game, None);
    client.walk(giver, Some(QUEST)).unwrap();
    assert!(client.send(quest_reply(QUEST, true)).unwrap().changed);
    visible(&client.game, Some(0));
    assert!(!pick(&mut client.game, CHARACTER, &kittens[4], &mut client.now).changed);
    for (i, kitten) in kittens.iter().take(4).enumerate() {
        visible(&client.game, Some(i));
        assert!(removed(&pick(&mut client.game, CHARACTER, kitten, &mut client.now), kitten.guid));
        client.game = fixture.reload_serialized(&client.game);
        visible(&client.game, None);
        assert_eq!(counts(&client.game, QUEST)[2 * i], 1);
        client.now += 100;
        talk(&mut client.game, &at, giver, client.now);
    }
    visible(&client.game, Some(4));
    assert!(client.send(quest_abandon(QUEST)).unwrap().changed);
    client.game = fixture.reload_serialized(&client.game);
    visible(&client.game, None);
    play_route(&mut client, quest, giver, &std::cell::OnceCell::new(), 1);
    visible(&fixture.reload_serialized(&client.game), None);
}

#[test]
fn belladonnas_honey_targets_follow_the_personal_step_across_reconnect_and_abandon() {
    use npc_quest_chain::{click_from, counts, pickups, quest_abandon, removed};
    const HONEY: u32 = 3_950_877;
    let fixture = Fixture::minimal(CHARACTER).with_bulk_quests();
    fixture.copy_content("quest_nodes.json");
    let book = shipped();
    let quest = &book.records[&HONEY];
    let (cave, giver) = book.giver(CHARACTER, quest.giver_npc_id).unwrap();
    let mut client = Client::new(fixture.game(None), cave.clone());
    let vats = pickups("quest-corrupted-bixie-honey");
    let hidden = |game: &Gameplay| vats.iter().all(|v| game.npc_model(v.guid).is_none());
    assert!(hidden(&client.game));
    let nodes = std::cell::OnceCell::new();
    play_route(&mut client, &book.records[&3_950_036], giver, &nodes, 1);
    assert!(hidden(&client.game), "finishing Bad Apples is not acceptance");
    client.at = cave.clone();
    client.walk(giver, Some(HONEY)).unwrap();
    assert!(hidden(&client.game), "an offer does not activate a vat");
    assert!(client.send(quest_reply(HONEY, true)).unwrap().changed);
    let here = [-1423.04, -36.55, 38.99]; // open ground beside the eastern storage vat
    let vat = vats.iter().find(|v| v.presentation.terrain_object_id == Some(1254769564)).unwrap();
    client.now += 100;
    let hit = click_from(&mut client.game, CHARACTER, vat.guid, 0, here, client.now);
    assert!(removed(&hit, vat.guid));
    client.game = fixture.reload_serialized(&client.game);
    assert_eq!(counts(&client.game, HONEY), [1, 0]);
    assert!(!hidden(&client.game));
    client.at = character_at_for(CHARACTER, 0, here);
    client.game.update_npc_visibility(&client.at).unwrap();
    assert!(client.send(quest_abandon(HONEY)).unwrap().changed);
    assert!(hidden(&client.game));
    client.game = fixture.reload_serialized(&client.game);
    assert!(hidden(&client.game));
    client.at = cave;
    play_route(&mut client, quest, giver, &nodes, 1);
    assert!(hidden(&fixture.reload_serialized(&client.game)));
}

#[test]
fn cooking_table_and_holiday_food_reach_their_own_end_screen_and_pay_once() {
    let fixture = Fixture::minimal(CHARACTER);
    fixture.copy_content("consumables.json");
    // Unlike quest reward definitions, food bought from the shop isn't
    // necessarily present in the fixture's filtered item table.
    std::fs::copy(
        content_dir().with_file_name("release").join("item-table.json"),
        fixture.path().join("item-table.json"),
    ).unwrap();
    check_records(fixture, "table and holiday food", |q| matches!(q.id, 3050004 | 3958514 | 3958518));
}

impl Client {
    fn buy_and_use(&mut self, id: u32, index: usize, item: i32, needed: u32) {
        use gateway_vendor::{coin_buy_packet, count_definition};
        use npc_quest_chain::{coins, counts, send};
        use osfr_tools::item_bar::use_wire::{ImmediateActivation, encode_immediate_activation};
        let owned = |game: &Gameplay| count_definition(&game.state().inventory, item);
        let start = owned(&self.game);
        let before = coins(&self.game);
        self.send(coin_buy_packet(0, u32::MAX, item, needed)).unwrap();
        assert_eq!(owned(&self.game), start + needed, "quest {id}: buy {item}");
        assert!(coins(&self.game) < before);
        for used in 0..needed {
            let instance = self.game.state().inventory.items.into_iter()
                .find(|entry| entry.definition_id == item).unwrap().id;
            let check = encode_immediate_activation(ImmediateActivation::Check, instance);
            let consume = encode_immediate_activation(ImmediateActivation::Use, instance);
            let prompt = send(&mut self.game, &self.at, &check, self.now + 1);
            assert!(prompt.replies.iter().any(|p| p.starts_with(&[38, 0, 30, 0])), "check {item}");
            assert_eq!(counts(&self.game, id)[index], used);
            assert_eq!(owned(&self.game), start + needed - used);
            self.now += 2;
            send(&mut self.game, &self.at, &consume, self.now);
            assert_eq!(counts(&self.game, id)[index], used + 1, "quest {id}: consume {item}");
            send(&mut self.game, &self.at, &consume, self.now + 1);
            assert_eq!(counts(&self.game, id)[index], used + 1, "replayed confirmation");
            assert_eq!(owned(&self.game), start + needed - used - 1);
            // Eggnog lasts ten minutes from confirmation, not from the prompt.
            self.now += 600_000;
            if used + 1 < needed {
                self.game.tick(&self.at, self.now - 1).unwrap();
                assert!(self.game.consumable_effects().has_transform());
                let early = send(&mut self.game, &self.at, &check, self.now - 1);
                assert!(!early.replies.iter().any(|p| p.starts_with(&[38, 0, 30, 0])));
            }
            self.game.tick(&self.at, self.now).unwrap();
            assert!(!self.game.consumable_effects().has_transform());
        }
    }
}

#[test]
fn landmarks_and_alternative_speakers_reach_their_own_end_screen() {
    let fixture = Fixture::minimal(CHARACTER);
    fixture.copy_content("quest_nodes.json");
    check_routes(fixture, "landmark and alternative Talk", |steps| {
        steps.iter().any(|o| o["kind"] == "reach_poi" || o["kind"] == "any_of")
            && steps.iter().all(|o| match o["kind"].as_str() {
                Some("reach_poi" | "visit_position" | "collect_node" | "talk_to_npc") => true,
                Some("any_of") => o["alternatives"].as_array().unwrap().iter()
                    .all(|a| a["kind"] == "talk_to_npc"),
                _ => false,
            })
    });
}

/// This isolates the rank gate, not how the job earns its XP. Use the server
/// level command as in the regional suites; job_level_quest covers earned XP.
#[test]
fn rank_routes_wait_until_the_required_level_and_pay_once() {
    check_routes(Fixture::new(), "rank gate", |steps| {
        steps.iter().any(|o| o["kind"] == "job_level")
            && steps.iter().all(|o| matches!(o["kind"].as_str(), Some("job_level" | "talk_to_npc")))
    });
}

impl Client {
    fn cross_rank_gate(&mut self, quest: u32, index: usize, objective: &serde_json::Value) {
        use npc_quest_chain::{active_job, counts, objective_complete, realm_level};
        let level = objective["level"].as_u64().unwrap() as u32;
        assert_eq!(active_job(&self.game), objective["profile_id"].as_i64().unwrap() as i32);
        self.now += 100;
        realm_level(&mut self.game, &self.at, level - 1, self.now);
        assert_eq!(counts(&self.game, quest)[index], 0, "quest {quest} one rank short");
        self.now += 100;
        let reached = realm_level(&mut self.game, &self.at, level, self.now);
        assert!(objective_complete(&reached, quest, index as u32 + 1), "quest {quest} level {level}");
        assert_eq!(counts(&self.game, quest)[index], 1);
    }

    fn gather_for_quest(
        &mut self,
        quest: u32,
        index: usize,
        key: &str,
        quantity: u32,
        nodes: &osfr_tools::harvest_nodes::GatheringNodes,
    ) {
        use npc_quest_chain::{counts, objective_update, pick, removed};
        let sites: Vec<_> = nodes.actors()
            .filter(|node| nodes.pickup_kind(node.guid) == Some(key))
            .collect();
        if quest == 3_954_882 {
            let [site] = sites.as_slice() else { panic!("one site per ingredient") };
            if index == 0 {
                assert_eq!((site.model_id, site.presentation.terrain_object_id), (3635, Some(1254787309)));
            } else {
                assert_eq!((site.model_id, site.presentation.name_id), (83, Some(7604)));
                assert!((site.position[1] - 33.61).abs() < 0.02, "barrel must sit on the table");
            }
        }
        if quest == 3_950_877 {
            // Happy on the Inside: the errand starts in Memorial Caverns, but
            // the samples are at the Queensfields hive, not around Belladonna.
            assert_eq!((sites.len(), quantity), (7, 7));
            let vats: BTreeSet<_> = sites.iter()
                .map(|node| node.presentation.terrain_object_id.expect("existing honey vat"))
                .collect();
            assert_eq!(vats, BTreeSet::from([
                1254769564, 1254769565, 1254769569, 1254769576, 1254769635, 1254769636, 1254769784,
            ]));
            for node in &sites {
                let [x, _, z] = node.position;
                assert!((x + 1445.68).hypot(z - 49.89) < 75.0);
            }
            let refused = self.send(npc_interact(sites[0].guid)).unwrap();
            assert!(!refused.changed);
            assert_eq!(counts(&self.game, quest)[index], 0, "no honey from the cave");
        }
        let mut credit = 0;
        loop {
            let before = credit;
            for node in &sites {
                if self.game.npc_model(node.guid).is_none() {
                    continue;
                }
                let effect = match quest {
                    3070021 => Some(15497i32),
                    3070038 => Some(5244),
                    _ => None,
                };
                if effect.is_some() {
                    if quest == 3070038 {
                        assert_eq!(counts(&self.game, quest), [1, 6, 1, credit, 0]);
                        assert_eq!((sites.len(), quantity), (6, 6));
                        assert!((node.position[0] - 384.46).abs() < 20.0, "wrong lake");
                    } else {
                        assert_eq!(counts(&self.game, quest), [1, 1, 0, 0]);
                    }
                    self.at = character_at_for(CHARACTER, 0, node.position);
                    self.game.on_location(&self.at, self.now).unwrap();
                    assert_eq!(counts(&self.game, quest)[index], credit, "arrival is not use");
                }
                let reply = pick(&mut self.game, CHARACTER, node, &mut self.now);
                if let Some(id) = effect {
                    let fx = |p: &Vec<u8>| p.starts_with(&[35, 0, 16, 0])
                        && p[4..12] == node.guid.to_le_bytes() && p[20..24] == id.to_le_bytes();
                    assert!(reply.replies.iter().any(fx));
                    let again = pick(&mut self.game, CHARACTER, node, &mut self.now);
                    assert!(!again.replies.iter().any(fx));
                    assert_eq!(counts(&self.game, quest)[index], credit + 1);
                }
                credit += 1;
                assert!(removed(&reply, node.guid), "{quest}: {key} did not disappear");
                assert!(objective_update(&reply, quest, index as u32 + 1, credit),
                    "{quest}: {key} pickup {credit} not credited");
                if credit == quantity {
                    return;
                }
            }
            assert!(credit > before, "{quest}: no visible {key} at {credit}/{quantity}");
            // Some objectives require multiple harvests of the same pool.
            self.now += 30_000;
            self.game.tick(&self.at, self.now).unwrap();
        }
    }
}

/// A giver can offer a quest even when a later speaker is unreachable, another
/// quest steals Talk, or the reward cannot be paid. Walk each route independently.
fn check_routes(fixture: Fixture, family: &str, includes: impl Fn(&[serde_json::Value]) -> bool) {
    check_records(fixture, family, |q| includes(&q.objectives));
}

fn check_records(fixture: Fixture, family: &str, includes: impl Fn(&RawQuest) -> bool) {
    let shipped = shipped();
    let fixture = fixture.with_bulk_quests();
    let nodes = std::cell::OnceCell::new();
    // The release supplies seasonal rewards such as Alyssa's egg separately.
    std::fs::copy(
        content_dir().with_file_name("release").join("item-table-supplement.json"),
        fixture.path().join("item-table-supplement.json"),
    ).unwrap();
    let quests: Vec<_> = shipped.enabled().into_iter().filter(|id| {
        let record = &shipped.records[id];
        !record.objectives.is_empty() && includes(record)
    }).collect();
    assert!(!quests.is_empty());
    let mut steps = 0;
    let mut repeats = 0;
    let path = fixture.path().join("route-save.json");
    shipped.visit_layers(&fixture, &quests, true, |base, layer| {
        for &id in layer {
            let quest = &shipped.records[&id];
            let (mut at, giver) = shipped.giver(CHARACTER, quest.giver_npc_id).unwrap();
            if matches!(id, sunstone::MITCH | sunstone::HARLEY) {
                at.zone_id = 0; // Regional placement labels are not the runtime continent.
            }
            let mut client = Client::new(base.clone(), at.clone());
            let interval = shipped.engine.repeat_hours(id).map(|hours| u64::from(hours) * 3_600_000);
            steps += quest.objectives.len();
            for run in 1..=if interval.is_some() { 2 } else { 1 } {
                play_route(&mut client, quest, giver, &nodes, run);
                let snapshot = game_store::Snapshot {
                    character: client.at.clone(),
                    gameplay: Some(client.game.state()),
                    pets: None,
                };
                game_store::save(&path, &snapshot).unwrap();
                let loaded = game_store::load_or_create(&path, at.clone()).unwrap().gameplay.unwrap();
                let journal = loaded.npc_quests.as_ref().unwrap();
                assert_eq!(journal.completions(id), run, "quest {id}: saved completion");
                assert_eq!(journal.pending_turnin, None, "quest {id}: saved hand-in");
                // Unlike the hand-in delta, the persisted wallet includes all
                // coin piles collected in the arena.
                let wallet = snapshot.gameplay.as_ref().unwrap().inventory.coins;
                assert_eq!(loaded.inventory.coins, wallet, "quest {id}: saved balance");
                if let Some(ms) = interval {
                    let last = journal.repeats.get(id).expect("missing cooldown").last;
                    assert_eq!(last * 1_000, gates::OPEN_MS + u64::from(run - 1) * ms, "quest {id}");
                    if run == 1 {
                        repeats += 1;
                        client = gates::replay(&fixture, loaded, quest, gates::OPEN_MS + ms, at.clone());
                    }
                }
            }
        }
    });
    println!("{} {family} quests, {steps} objectives, {repeats} paid replays", quests.len());
}

fn play_route(
    client: &mut Client,
    quest: &RawQuest,
    giver: u64,
    nodes: &std::cell::OnceCell<osfr_tools::harvest_nodes::GatheringNodes>,
    run: u32,
) {
    use npc_quest_chain::{
        active_job, coins, counts, end_screen_reward, pending_turnin, release_end_screen, talk,
    };
    let shipped = shipped();
    let id = quest.id;
    // As on a fresh login, equip and scale the combatant before the first Go.
    if battles::route(id).is_some() || quest.objectives.iter().any(|o| o["kind"] == "defeat" || o["kind"] == "use_item") {
        client.game.initialize_world(&client.at, client.now).unwrap();
    }
    client.walk(giver, Some(id)).unwrap_or_else(|error| panic!("quest {id}: {error}"));
    assert!(client.send(quest_reply(id, true)).unwrap().changed, "accept {id}");
    if id == 3010032 {
        let menu = client.send(npc_interact(giver)).unwrap();
        assert_eq!(npc_quest_chain::find_menu_option(&menu, 30139), None, "not before the clusters");
    }
    if matches!(id, 3030022 | 3030036 | 3030042) {
        assert_eq!(counts(&client.game, id - 1), [0, 1, 0], "Fernando before the required rank");
    }
    let mut last = giver;
    let mut conversation_end = None;
    let mut fights = battles::route(id).map(|ids| ids.iter());
    for (i, objective) in quest.objectives.iter().enumerate() {
        if objective["kind"] == "enter_fight" {
            // The very next objective is fought inside this same entry.
            let next = &quest.objectives[i + 1];
            if next["kind"] == "complete_dungeon" {
                assert_eq!(next["encounter_id"], objective["fight_id"]);
            } else {
                assert_eq!(next["kind"], "defeat");
            }
            assert_eq!(counts(&client.game, id)[i], 0);
            continue;
        }
        if id == 3110023 && i == 1 {
            assert_eq!(counts(&client.game, id), [1, 1, 0], "medicine in the same Howling Hills visit");
            continue;
        }
        if id == 3_000_050 && i == 3 {
            assert_eq!(counts(&client.game, id), [1, 1, 1, 1, 0, 0], "defeat and antidote in one visit");
            continue;
        }
        if id == 3110011 && i == 2 {
            assert_eq!(counts(&client.game, id), [1, 1, 3, 0]);
            continue;
        }
        if id == 3160012 && i == 2 {
            assert_eq!(counts(&client.game, id), [1, 1, 1, 0, 0], "talk before leaving the cave");
            continue;
        }
        if id == 3160033 && (i == 0 || i == 2) {
            // Discover, defeat and speak in the same Briarheart visit.
            assert_eq!(counts(&client.game, id)[i], u32::from(i == 2));
            continue;
        }
        if objective["node_type"] == "quest-kluggenkrush-stash" {
            // Picked up before leaving the Commander’s room, in the preceding step.
            assert_eq!(counts(&client.game, id)[i], 1);
            continue;
        }
        if id == 3010032 && i == 1 {
            use osfr_tools::npc_interaction::decode_coin_merchant_list_165_10;
            assert_eq!(counts(&client.game, id), [6, 0, 0]);
            client.at = shipped.giver(CHARACTER, quest.giver_npc_id).unwrap().0;
            let menu = client.send(npc_interact(giver)).unwrap();
            let open = client.send(npc_select(giver, menu_option(&menu, 30139))).unwrap();
            let list = open.replies.iter().find(|p| p.starts_with(&[165, 0, 10, 0])).unwrap();
            let window = decode_coin_merchant_list_165_10(list).unwrap();
            assert_eq!(window.entries.iter().map(|item| item.item_id).collect::<Vec<_>>(), [45094]);
            let buy = |units| gateway_vendor::coin_buy_packet(giver, window.fields[0], 45094, units);
            let wallet = coins(&client.game);
            client.send(buy(2)).unwrap();
            assert_eq!(coins(&client.game), wallet);
            client.send(buy(1)).unwrap();
            client.send(buy(1)).unwrap();
            assert_eq!(coins(&client.game), wallet - 12_000);
            assert_eq!(counts(&client.game, id), [6, 1, 0]);
            assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), 45094), 1);
            let menu = client.send(npc_interact(giver)).unwrap();
            assert_eq!(npc_quest_chain::find_menu_option(&menu, 30139), None);
            continue;
        }
        if objective["item_id"] == snowmen::COAL && objective["kind"] == "collect_item"
            || objective["model_id"] == snowmen::SNOWMAN
        {
            client.pelt_snowmen(quest, i);
            continue;
        }
        if battles::fight_step(objective) || (fights.is_some() && objective["kind"] == "collect_item") {
            if let Some(route) = &mut fights {
                client.fight_waves(quest, i, *route.next().unwrap());
            } else {
                client.fight_pack(quest, i);
            }
            continue;
        }
        if objective["kind"] == "use_ability" {
            if objective["ability_id"] == 62001 || objective["ability_id"] == 62561 {
                // Target Vitals and Vitamins open the next step during their respective battles.
                let fight = if objective["ability_id"] == 62001 { 12301 } else { 14017 };
                assert_eq!(quest.objectives[i + 1]["in_fight"], fight);
                assert_eq!(counts(&client.game, id)[i], 0);
                continue;
            }
            // Cast during the preceding fight, before leaving the arena.
            assert_eq!(counts(&client.game, id)[i], 1, "quest {id} ability");
            continue;
        }
        if objective["kind"] == "client_reported" {
            let goal = objective["client_id"].as_u64().unwrap() as u32;
            let claim = [&[45, 0, 7][..], &goal.to_le_bytes()].concat();
            assert_eq!(counts(&client.game, id)[i], 0);
            assert!(client.send(claim.clone()).unwrap().changed);
            assert_eq!(counts(&client.game, id)[i], 1);
            assert!(!client.send(claim).unwrap().changed);
            continue;
        }
        if objective["kind"] == "use_item" {
            client.buy_and_use(id, i, objective["item_id"].as_i64().unwrap() as i32,
                objective["count"].as_u64().unwrap() as u32);
            continue;
        }
        if chef::order(quest) {
            if objective["kind"] == "interact_actor" {
                client.open_quest_kitchen(quest, i);
                continue;
            }
            if objective["kind"] == "collect_item" {
                client.buy_broth(quest, i);
                continue;
            }
            if let Some(recipe) = chef::recipe_id(objective) {
                client.cook_order(quest, i, recipe);
                continue;
            }
        }
        if gathering::smelt_recipe(objective).is_some() {
            client.smelt_order(quest, i);
            continue;
        }
        if objective["kind"] == "craft_recipe" {
            client.forge_order(quest, i);
            continue;
        }
        if let Some(lure) = angling::lure(objective) {
            client.buy_supply(9_000_000_101, lure, 1, 50);
            assert_eq!(counts(&client.game, id)[i], 1, "quest {id}: a bought lure");
            continue;
        }
        if let Some(hole) = angling::hole(objective) {
            client.fish_for(quest, i, hole);
            continue;
        }
        if objective["kind"] == "finish_minigame" && gathering::dig(quest) {
            client.dig(quest, i);
            continue;
        }
        if let Some(board) = gathering::board(quest, objective) {
            if id == 3010023 { assert_eq!(board, 117); }
            client.play_boards(quest, i, board);
            if id == 3010023 && i == 2 && active_job(&client.game) != 35 {
                client.send(npc_quest_chain::select_job(35)).unwrap();
            }
            continue;
        }
        if let Some(game) = defense::game(objective, run) {
            client.defend(quest, i, game);
            continue;
        }
        if objective["kind"] == "interact_actor"
            && quest.objectives.get(i + 1).is_some_and(|o| {
                boards::board_game(o) || defense::game(o, run).is_some() || challenges::course(o).is_some()
            })
        {
            // The same prop click both advances this step and opens the game menu.
            continue;
        }
        if music::stand_click(objective) {
            // A music stand has songs, not a separate Talk option.
            continue;
        }
        if music::song(objective) {
            client.perform(quest, i);
            continue;
        }
        if boards::board_game(objective) {
            client.play_table(quest, i);
            continue;
        }
        if objective["kind"] == "finish_minigame" {
            if derby::route(quest) {
                client.derby_order(quest, i);
            } else if racing::route(quest) {
                client.race_order(quest, i);
            } else if objective["minigame_id"] == 79 {
                client.practice(id, i);
            } else if let Some(course) = challenges::course(objective) {
                client.play_course(quest, i, course);
            } else if let Some(row) = football::row(objective) {
                client.play_soccer(id, i, row);
            } else if let Some(deck) = cards::deck(objective) {
                client.duel(id, i, deck);
            } else {
                panic!("quest {id}: no driver for {objective}");
            }
            continue;
        }
        // The bucket's game menu, not a separate Talk option, credits its use.
        if let Some(next) = quest.objectives.get(i + 1).and_then(challenges::course)
            && next.stages[0].bucket.is_some()
            && objective["npc_id"] == next.giver
        {
            continue;
        }
        if objective["kind"] == "job_level" {
            if id == 3030021 && run == 1 && counts(&client.game, id)[i] != 0 {
                // The continuous Highroad run reaches Petra already past rank five.
                assert_eq!(counts(&client.game, id), [1, 0, 0]);
            } else {
                client.cross_rank_gate(id, i, objective);
            }
            continue;
        }
        if objective["kind"] == "trick_or_treat" {
            let assigned = client.game.state().npc_quests.unwrap().treats.unwrap();
            for (index, actor) in assigned.targets().enumerate() {
                client.at.zone_id = 0;
                client.at.position = client.game.npc_table().unwrap().actor_position(actor).unwrap();
                client.game.on_local_emote(&client.at, 219).unwrap();
                client.now += 10;
                npc_quest_chain::interact(&mut client.game, &client.at, actor, client.now);
                assert_eq!(counts(&client.game, id)[i], index as u32 + 1, "quest {id} at {actor}");
            }
            continue;
        }
        if matches!(objective["kind"].as_str(), Some("visit_position" | "reach_poi" | "emote_at")) {
            if id == 3160032 {
                for actor in [9_000_000_209, 9_500_000_221] {
                    assert_eq!(client.game.npc_model(actor), None, "Sven left after Ironfist");
                }
            }
            let position = serde_json::from_value(objective["position"].clone()).unwrap();
            if matches!(id, sunstone::MITCH | sunstone::HARLEY) {
                sunstone::visit(client, id, i, position, giver);
            } else {
                client.at = character_at_for(CHARACTER, objective["zone_id"].as_u64().unwrap() as u32, position);
                client.now += 10;
                client.game.on_location(&client.at, client.now).unwrap();
            }
            if objective["kind"] == "emote_at" {
                assert_eq!(counts(&client.game, id)[i], 0, "quest {id} auto-advanced on arrival");
                let phrase = objective["phrase_id"].as_u64().unwrap() as u32;
                client.game.on_local_emote(&client.at, phrase).unwrap();
            }
            assert_eq!(counts(&client.game, id)[i], 1, "quest {id} visit {}", i + 1);
            continue;
        }
        if objective["kind"] == "collect_node" {
            client.gather_for_quest(
                id, i, objective["node_type"].as_str().unwrap(),
                objective["quantity"].as_u64().unwrap() as u32,
                nodes.get_or_init(npc_quest_chain::shipped_nodes),
            );
            continue;
        }
        if objective["kind"] == "any_of" {
            let count = objective["count"].as_u64().unwrap() as usize;
            let alternatives = objective["alternatives"].as_array().unwrap();
            for (j, speaker) in alternatives.iter().take(count).enumerate() {
                let npc = speaker["npc_id"].as_u64().unwrap();
                (client.at, last) = shipped.giver(CHARACTER, npc).unwrap();
                client.now += 10;
                talk(&mut client.game, &client.at, last, client.now);
                assert_eq!(counts(&client.game, id)[i], j as u32 + 1, "quest {id} at {npc}");
            }
            continue;
        }
        if objective["kind"] == "interact_actor" && story_lines::LINE.contains(&id) {
            let actor = objective["actor_guid"].as_u64().unwrap();
            client.at.position = client.game.npc_table().unwrap().actor_position(actor).unwrap();
            client.now += 10;
            npc_quest_chain::interact(&mut client.game, &client.at, actor, client.now);
            assert_eq!(counts(&client.game, id)[i], 1, "quest {id} at {actor}");
            continue;
        }
        let delivery = (objective["kind"] == "deliver_item").then(|| {
            if gathering::gems(quest) {
                client.mine_order(quest, i);
            }
            let item = objective["item_id"].as_i64().unwrap() as i32;
            let needed = objective["quantity"].as_u64().unwrap() as u32;
            let bag = gateway_vendor::count_definition(client.game.inventory_state(), item);
            assert!(bag >= needed, "quest {id} needs {needed} of {item}, has {bag}");
            (item, bag - needed)
        });
        let npc = objective["npc_id"].as_u64().unwrap();
        (client.at, last) = shipped.giver(CHARACTER, npc)
            .unwrap_or_else(|| panic!("quest {id}: no actor for {npc}"));
        let stock = |c: &Client| [2881, 2890, 21809].map(|item| gateway_vendor::count_definition(c.game.inventory_state(), item));
        let crops = (id == 3953324 && i == 3).then(|| stock(client));
        let bundles = |c: &Client| [2884, 2882, 2880].map(|item| gateway_vendor::count_definition(c.game.inventory_state(), item));
        let order = (id == 3010023 && i == 3).then(|| bundles(client));
        client.now += 10;
        let talked = talk(&mut client.game, &client.at, last, client.now);
        if id == 3030021 && i == 1 {
            assert_eq!(npc_quest_chain::dialogue_body(&talked), 388647);
        }
        if let Some(before) = order {
            assert_eq!(npc_quest_chain::dialogue_body(&talked), 90280);
            assert_eq!(bundles(client), before.map(|count| count - 3));
            assert_eq!(pending_turnin(&client.game), None, "Bilter still needs the report");
        }
        if id == 3010027 && i < 2 {
            assert_eq!(npc_quest_chain::dialogue_body(&talked), [100892, 100894][i]);
            assert_eq!(counts(&client.game, id)[i], 0, "hear the confession first");
            assert!(client.game.npc_model(9_500_000_229).is_some());
            assert!(client.game.npc_model(9_500_002_006).is_some());
        }
        if id == 3010022 && i < 2 {
            assert_eq!(client.game.npc_model(9_500_002_005), (i == 1).then_some(551));
            assert_eq!(npc_quest_chain::dialogue_body(&talked), [77848, 77852][i]);
            assert_eq!(counts(&client.game, id)[i], 0, "finish both lines");
        }
        if id == 3160015 {
            assert_eq!(client.game.npc_model(9_600_000_315), (i == 0).then_some(221));
            assert_eq!(client.game.npc_model(9_000_000_154), (i != 0).then_some(221));
        }
        if id == 3110012 {
            use npc_quest_chain::dialogue_body;
            assert_eq!(dialogue_body(&talked), 92145);
            for (row, line) in [(1, 92147), (1, 92149), (2, 92154), (1, 92149)] {
                assert_eq!(dialogue_body(&client.send(dialogue_choice(row)).unwrap()), line);
            }
            client.send(dialogue_choice(-1)).unwrap();
            assert_eq!(counts(&client.game, id), [1, 0]);
            assert_eq!(pending_turnin(&client.game), None);
            client.now += 10;
            assert_eq!(dialogue_body(&talk(&mut client.game, &client.at, last, client.now)), 92145);
        }
        if id == 3110022 && i != 4 {
            assert_eq!(counts(&client.game, id)[i], 0, "finish the conversation first");
            assert_eq!(npc_quest_chain::dialogue_body(&talked), if i == 0 { 92415 } else { 21859 });
        }
        if id == 3030038 && i == 0 {
            assert_eq!(npc_quest_chain::dialogue_body(&talked), 100314);
            assert!(!client.game.can_join_group_battle(14112), "Sampson must finish his line first");
        }
        if matches!(id, 3030032..=3030034) {
            assert!(!matches!(npc, 9_500_000_498 | 9_500_000_530), "not the Sanctuary actors");
            if let Some(line) = objective["dialogue_string_id"].as_u64() {
                assert_eq!(npc_quest_chain::dialogue_body(&talked), line as u32, "quest {id} speaker {npc}");
                assert_eq!(counts(&client.game, id)[i], 0, "wait for the response");
            }
        }
        if id == 3_160_023 && i == 0 {
            assert_eq!((npc, npc_quest_chain::dialogue_body(&talked)), (9_000_000_190, 115699));
            assert_eq!(pending_turnin(&client.game), None, "Osgood still needs the report");
        }
        if id == 3_958_651 && i == 0 {
            sunstone::mac_refuses_and_reopens(client, last, &talked);
        }
        if id == HEWEYS_ESCAPE {
            match i {
                0 => assert_eq!((npc, npc_quest_chain::dialogue_body(&talked)), (9_000_000_015, 436533)),
                2 => assert_eq!((npc, npc_quest_chain::dialogue_body(&talked)), (9_000_000_102, 436535)),
                3 => assert_eq!(npc, 9_000_000_402),
                _ => panic!("unexpected Hewey interview at step {i}"),
            }
        }
        if let Some([honey, turnips, gumbo]) = crops {
            let after = stock(client);
            assert_eq!(after, [honey - 6, turnips - 6, gumbo + 1]);
        }
        if let Some((item, left)) = delivery {
            assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), item),
                left, "quest {id} delivery of {item}");
        }
        if objective["complete_after_dialogue"] == true {
            // Only the last answer of a terminal conversation sends 49/13, without a 301.
            let screens = |out: &Outcome| out.replies.iter()
                .filter(|p| npc_quest_chain::has_family(p, 49, 13, Some(id))).count();
            let mut response = talked;
            let mut answer = |row| {
                assert_eq!(screens(&response), 0, "premature hand-in for {id}");
                response = client.send(dialogue_choice(row)).unwrap();
            };
            for line in objective["lines"].as_array().unwrap() {
                if let Some(choices) = line["choices"].as_array().filter(|c| !c.is_empty()) {
                    let (index, choice) = choices.iter().enumerate()
                        .find(|(_, c)| c["retry"] != true).expect("advancing answer");
                    answer(index as i32 + 1);
                    for _ in choice["then"].as_array().into_iter().flatten() {
                        answer(1);
                    }
                } else {
                    // A missing label still draws the default Continue response.
                    answer(1);
                }
            }
            let terminal = i + 1 == quest.objectives.len();
            assert_eq!(screens(&response), usize::from(terminal), "quest {id} end screens");
            if terminal {
                conversation_end = Some(response);
            }
        }
        if id == 3010027 && i < 2 {
            for actor in [9_500_000_229, 9_500_002_006] {
                assert_eq!(client.game.npc_model(actor).is_some(), i == 0, "leave together after the slip");
            }
        }
        if id == 3010022 {
            assert_eq!(client.game.npc_model(9_500_002_005), (i == 0).then_some(551));
        }
        // One Talk can credit two quests with the same target (Sister Feud
        // and Such a Show Off!). Finish the first card, then speak again.
        while let Some(other) = pending_turnin(&client.game).filter(|q| *q != id) {
            release_end_screen(
                &mut client.game, &client.at, other, last,
                shipped.records[&other].end_text_string_id, client.now + 2,
            );
            client.send(quest_end_reply(other)).unwrap();
            assert_eq!(quest_status(&client.game, other), QuestStatus::Completed);
            client.now += 10;
            talk(&mut client.game, &client.at, last, client.now);
        }
        assert_eq!(counts(&client.game, id)[i], 1, "quest {id} step {} at {npc}", i + 1);
    }
    let final_step = quest.objectives.last().unwrap();
    if !matches!(final_step["kind"].as_str(), Some("talk_to_npc" | "any_of" | "deliver_item"))
        || battles::fight_step(final_step)
        || angling::hole(final_step).is_some()
    {
        let target = shipped.engine.turnin_npc_id(id).unwrap();
        (client.at, last) = shipped.giver(CHARACTER, target).unwrap();
        client.now += 10;
        talk(&mut client.game, &client.at, last, client.now);
    }
    assert_eq!(pending_turnin(&client.game), Some(id), "quest {id} hand-in");
    let end = if final_step["complete_after_dialogue"] == true {
        let out = conversation_end.expect("the final answer opens the reward screen");
        npc_quest_chain::end_screen_from(out, id, last, quest.end_text_string_id)
    } else {
        release_end_screen(
            &mut client.game, &client.at, id, last, quest.end_text_string_id, client.now + 2,
        )
    };
    let (pay, _) = quest.reward_totals(active_job(&client.game));
    assert_eq!(end_screen_reward(&end), (pay, quest.reward_stars()), "quest {id}");
    let scythes = |c: &Client| gateway_vendor::count_definition(c.game.inventory_state(), 75102);
    let before_scythes = (id == 3110022).then(|| scythes(client));
    let snack = matches!(id, 3953323 | 3953324);
    let reward = (gathering::gems(quest) || snack || matches!(id, 3090030 | 3958642 | 3958658 | 3958663)).then(|| {
        let item = quest.rewards[0]["items"][0]["definition_id"].as_i64().unwrap() as i32;
        if snack { assert_eq!((item, pay), (31256, 26)); }
        (item, gateway_vendor::count_definition(client.game.inventory_state(), item))
    });
    // Measure at hand-in, after any separate battle wheel payout.
    let brawler_gear = |game: &Gameplay| {
        [75_857, 75_854].map(|item| gateway_vendor::count_definition(game.inventory_state(), item))
    };
    let gear = (id == HEWEYS_ESCAPE).then(|| brawler_gear(&client.game));
    let before = coins(&client.game);
    let prizes = (id == sunstone::HARLEY).then(|| sunstone::prizes(&client.game));
    if id == 3010034 { assert_eq!(pay, 98, "Bilter's bounty, separate from the wheel"); }
    let archer_xp = (id == 3010031).then(|| npc_quest_chain::profile_xp(&client.game, 35));
    let paid = client.send(quest_end_reply(id)).unwrap();
    if let Some(xp) = archer_xp {
        assert_eq!(pay, 60);
        assert_eq!(npc_quest_chain::profile_xp(&client.game, 35), xp + 263);
    }
    if let Some(before) = prizes {
        assert_eq!(&end[26 + 57..26 + 61], &8609_i32.to_le_bytes(), "Mystery Reward, not the quest title");
        assert_eq!(sunstone::prizes(&client.game), before + 1);
    }
    if let Some(old) = gear {
        assert_eq!(brawler_gear(&client.game), old.map(|count| count + 1));
    }
    if id == 3958663 {
        assert!(gateway_vendor::count_definition(client.game.inventory_state(), 910227) > 0,
            "Noggle needs proof of a Sunstone but doesn't take it");
    }
    if let Some((item, old)) = reward {
        assert_eq!(gateway_vendor::count_definition(client.game.inventory_state(), item), old + if snack { 5 } else { 1 });
    }
    assert!(paid.changed, "quest {id} did not pay");
    if let Some(before) = before_scythes {
        assert_eq!(scythes(client), before + 1, "Michi awards the Jagged Scythe");
    }
    assert_eq!(quest_status(&client.game, id), QuestStatus::Completed, "quest {id}");
    assert_eq!(coins(&client.game), before + pay, "quest {id}");
    assert_packet_changes_nothing(
        &mut client.game, &client.at, &quest_end_reply(id), client.now + 10, "repeat claim",
    );
    if id == 3_020_033 {
        assert!(client.game.state().learned_recipes.contains(&205), "Red teaches Metal Cactoid Illusion");
        // Veins are world resources, not quest-only props. After payment both
        // grades still respawn and pay materials without reopening the order.
        for board in [335, 336] {
            let before = gateway_vendor::count_definition(client.game.inventory_state(), 910227);
            client.play_board(board, 0, Some(910227));
            assert!(gateway_vendor::count_definition(client.game.inventory_state(), 910227) > before);
            assert_eq!(quest_status(&client.game, id), QuestStatus::Completed);
            assert_eq!(pending_turnin(&client.game), None);
        }
    }
    if snack {
        client.now += 10;
        let Step::Offer((_, next)) = client.step(giver).unwrap() else { panic!("Snow Place Like Home missing after {id}") };
        assert_eq!(next.quest_id, 3953315);
        assert!(client.send(quest_reply(next.quest_id, false)).unwrap().changed);
    }
}

#[test]
fn every_enabled_quest_is_offered_by_its_own_giver() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    let enabled = shipped.enabled();
    let pass = shipped.walk_layers(&fixture, &enabled);
    let mut failures: Vec<String> = pass
        .unplaced
        .iter()
        .map(|quest| format!("quest {quest}: its giver has no placed, drawable actor"))
        .collect();
    for walk in &pass.walks {
        let offers = match &walk.offers {
            Ok(offers) => offers,
            Err(error) => {
                failures.push(format!("giver {} {:?}: {error}", walk.giver, walk.targets));
                continue;
            }
        };
        let ids: Vec<u32> = offers.iter().map(|offer| offer.1.quest_id).collect();
        for target in &walk.targets {
            let count = ids.iter().filter(|id| *id == target).count();
            if count != 1 {
                failures.push(format!(
                    "quest {target}: giver {} offered it {count} times ({ids:?})",
                    walk.giver
                ));
            }
        }
        for offer in offers {
            if let Err(error) = shipped.check_offer(walk.giver, offer) {
                failures.push(format!("giver {}: {error}", walk.giver));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "enabled quests the real menu does not offer:\n{}",
        failures.join("\n")
    );
    assert!(
        pass.historical
            .keys()
            .all(|quest| HISTORICAL_PREREQUISITE.contains(quest)),
        "enabled quests only a save with a disabled prerequisite reaches: {:?}",
        pass.historical
    );
    println!(
        "{} enabled quests offered in {} giver walks; historical prerequisites: {:?}",
        enabled.len(),
        pass.walks.len(),
        pass.historical
    );
}

#[test]
fn a_disabled_quest_is_never_offered() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    // A disabled record with objectives is refused by the disabled flag alone;
    // an empty one is refused twice over and is not sampled. The loader binds
    // a quest to its own giver only, so that giver is the one menu that could
    // leak it, stale row listing included. Each walk takes every offer the
    // giver makes to a save that completed the record's chain.
    let sample: Vec<u32> = shipped
        .records
        .values()
        .filter(|record| !shipped.engine.is_enabled(record.id) && !record.objectives.is_empty())
        .map(|record| record.id)
        .collect();
    let pass = shipped.walk_layers(&fixture, &sample);
    for walk in &pass.walks {
        let offers = walk
            .offers
            .as_ref()
            .unwrap_or_else(|error| panic!("giver {}: {error}", walk.giver));
        for offer in offers {
            shipped
                .check_offer(walk.giver, offer)
                .unwrap_or_else(|error| panic!("giver {}: {error}", walk.giver));
        }
    }
    assert!(
        !pass.walks.is_empty(),
        "no disabled record has a placed giver"
    );
    println!(
        "disabled records walked at {} givers; no placed giver: {:?}",
        pass.walks.len(),
        pass.unplaced
    );
}

#[test]
fn an_out_of_range_or_wrong_giver_click_offers_nothing() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    let (mut client, quest, actor) = shipped.root_offer(&fixture);
    // Back to a quest the giver would offer, so every refusal below is the click's.
    assert!(client.send(quest_reply(quest, false)).unwrap().changed);
    let at = client.at.clone();

    // The wrong giver: a placed, drawable NPC that gives no enabled quest, so
    // its Talk has nothing to offer. A giver of disabled quests only comes
    // first (its Talk opens a real quest dialogue); any other NPC is the
    // fallback once content enables those.
    let (other_at, other) = shipped
        .actors
        .keys()
        .filter(|npc| {
            shipped
                .engine
                .quest_ids_for_giver(**npc)
                .all(|id| !shipped.engine.is_enabled(id))
        })
        .filter_map(|npc| {
            let no_quests = shipped.engine.quest_ids_for_giver(*npc).next().is_none();
            Some((no_quests, shipped.giver(CHARACTER, *npc)?))
        })
        .min_by_key(|(no_quests, _)| *no_quests)
        .map(|(_, giver)| giver)
        .expect("a placed NPC that gives no enabled quest");
    let mut far = at.clone();
    far.position[0] += 100.0;
    let mut wrong_zone = at.clone();
    wrong_zone.zone_id += 1;
    let truncated = npc_interact(actor)[..12].to_vec();
    let mut bad_flag = npc_interact(actor);
    bad_flag[12] = 2;
    for (label, from, interact, target) in [
        ("an out-of-range click", far, npc_interact(actor), actor),
        ("a wrong-zone click", wrong_zone, npc_interact(actor), actor),
        (
            "a Talk at the wrong giver",
            other_at,
            npc_interact(other),
            other,
        ),
        ("a truncated 26/8", at.clone(), truncated, actor),
        ("a 26/8 with an invalid flag", at.clone(), bad_flag, actor),
    ] {
        client.assert_offers_nothing(&from, interact, target, label);
    }
    // Control: the same save at the giver is offered the quest again.
    let offers = client
        .walk(actor, Some(quest))
        .unwrap_or_else(|error| panic!("quest {quest} after the refusals: {error}"));
    assert_eq!(offers.len(), 1, "only the declined quest was left to offer");
}

#[test]
fn the_offer_survives_a_real_reload_and_is_per_character() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    // A giver with two enabled root quests under one job: one Talk offers one,
    // the next Talk the other.
    let mut roots = BTreeMap::<(u64, Option<i32>), Vec<u32>>::new();
    for quest in shipped.enabled() {
        let record = &shipped.records[&quest];
        if record.prerequisite_quest_ids.is_empty() && record.min_level.is_none() {
            roots
                .entry((record.giver_npc_id, record.job))
                .or_default()
                .push(quest);
        }
    }
    let ((giver, _), pair) = roots
        .into_iter()
        .find(|(_, quests)| quests.len() >= 2)
        .expect("a giver with two root quests under one job");
    let (at, actor) = shipped.giver(CHARACTER, giver).expect("a placed giver");
    let (state, _) = shipped.eligible(&fixture.game(None).state(), &pair);
    let mut a = Client::new(fixture.game(Some(state)), at.clone());
    let Ok(Step::Offer((_, first))) = a.step(actor) else {
        panic!("giver {giver} offers nothing")
    };
    assert!(pair.contains(&first.quest_id));
    accept(&mut a.game, &at, first.quest_id, 2_000);

    // The production save envelope, then the bind a reconnecting session runs.
    let path = fixture.path().join("t384-character.json");
    let reload = |game: &Gameplay| {
        let snapshot = game_store::Snapshot {
            character: at.clone(),
            gameplay: Some(game.state()),
            pets: None,
        };
        game_store::save(&path, &snapshot).expect("the save writes");
        let loaded = game_store::load_or_create(&path, at.clone()).expect("the save loads");
        Client::new(fixture.game(loaded.gameplay), at.clone())
    };
    let mut a = reload(&a.game);
    assert_eq!(quest_status(&a.game, first.quest_id), QuestStatus::Active);
    assert_eq!(pending_offer(&a.game), None);
    let Ok(Step::Offer((_, second))) = a.step(actor) else {
        panic!("the reloaded giver offers nothing")
    };
    assert_ne!(second.quest_id, first.quest_id);
    assert!(pair.contains(&second.quest_id));
    // A reload at the pending offer keeps it, and A accepts it afterwards.
    let mut a = reload(&a.game);
    assert_eq!(pending_offer(&a.game), Some(second.quest_id));

    // A second character has its own offer set and cannot accept A's offer.
    let (state, _) = shipped.eligible(&fixture.game_as(OTHER, None).state(), &pair);
    let mut b = Client::new(
        fixture.game_as(OTHER, Some(state)),
        character_at_for(OTHER, at.zone_id, at.position),
    );
    let Ok(Step::Offer((_, own))) = b.step(actor) else {
        panic!("giver {giver} offers the second character nothing")
    };
    assert_eq!(
        own.quest_id, first.quest_id,
        "A's accept does not change B's offer"
    );
    let b_at = b.at.clone();
    assert_packet_changes_nothing(
        &mut b.game,
        &b_at,
        &quest_reply(second.quest_id, true),
        3_000,
        "B accepting A's pending offer",
    );
    assert_eq!(pending_offer(&b.game), Some(first.quest_id));
    // Each accepts its own offer.
    accept(&mut b.game, &b_at, first.quest_id, 3_000);
    accept(&mut a.game, &at, second.quest_id, 3_000);
}

#[test]
fn the_offer_menu_does_not_consume_the_quest_or_the_actor() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    let (mut client, quest, actor) = shipped.root_offer(&fixture);
    assert!(client.send(quest_reply(quest, false)).unwrap().changed);
    let before = (client.game.state(), saved(&client.game));

    // Goodbye on the quest dialogue: the empty 26/4 EndDialog, no offer.
    let goodbye = goodbye_dialogue_choice()[0] as i32;
    let (rows, closed) = client.talk(actor, goodbye).expect("the giver talks");
    let title = shipped.title(quest);
    // The greeter's T773 pages may sit between them; this suite owns the offer's
    // quest row and the close, and `town_greeter_explainers` pins the pages.
    assert_eq!(
        (rows.first(), rows.last()),
        (
            Some(&quest_dialogue_choice(title)),
            Some(&goodbye_dialogue_choice())
        ),
        "the quest row leads and Goodbye ends the offer dialog"
    );
    assert_eq!(closed.replies, [[26, 0, 4, 0]]);
    assert_eq!(client.game.state(), before.0, "Goodbye changed the state");
    assert_eq!(saved(&client.game), before.1, "Goodbye changed the save");

    // The same giver reopens and offers the same quest again.
    let Ok(Step::Offer((_, offer))) = client.step(actor) else {
        panic!("the giver did not reopen its offer")
    };
    assert_eq!(offer.quest_id, quest);
    // Declining it leaves no quest, item, coin or XP change behind.
    assert!(client.send(quest_reply(quest, false)).unwrap().changed);
    assert_eq!(client.game.state(), before.0, "the offer changed the state");
    assert_eq!(saved(&client.game), before.1, "the offer changed the save");
}

#[test]
fn a_full_quest_log_is_told_by_the_giver() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    let (_, quest, actor) = shipped.root_offer(&fixture);
    let giver = shipped.records[&quest].giver_npc_id;
    let at = shipped.giver(CHARACTER, giver).unwrap().0;
    let mut state = fixture.game(None).state();
    let journal = &mut state.npc_quests.as_mut().unwrap().quests;
    let others = shipped.records.values().filter(|other| {
        shipped.engine.is_enabled(other.id) && other.giver_npc_id != giver
            && other.objectives.iter().all(|goal| goal["npc_id"] != giver)
    });
    for other in others.take(150) {
        let counts = vec![0; other.objectives.len()];
        journal.insert(other.id, QuestProgress { status: QuestStatus::Active, counts });
    }
    let mut client = Client::new(fixture.game(Some(state)), at);
    let menu = client.send(npc_interact(actor)).unwrap();
    let talk = client.send(npc_select(actor, menu_option(&menu, TALK_LABEL))).unwrap();
    let line = b"Your quest log is full";
    assert!(talk.replies.iter().any(|packet| packet.windows(line.len()).any(|part| part == line)));
    let journal = client.game.state().npc_quests;
    let limits = CharacterEligibility::default();
    let engine = QuestEngine::from_split_content(&content_dir(), CHARACTER, limits, journal).unwrap();
    assert_eq!(
        osfr_tools::quest_markers::marker_for(&engine, giver),
        Some(osfr_tools::quest_markers::QuestMarker::Available),
        "the mark stays, so that the player asks"
    );
}

#[test]
fn the_gate_uses_no_dev_commands() {
    let shipped = shipped();
    let fixture = Fixture::new().with_bulk_quests();
    let (client, quest, _) = shipped.root_offer(&fixture);
    for header in &MENU_REQUESTS[..3] {
        assert!(
            client.sent.iter().any(|packet| packet.starts_with(header)),
            "the pass never sent {header:?}"
        );
    }
    let other = client.sent.iter().find(|packet| {
        !MENU_REQUESTS
            .iter()
            .any(|header| packet.starts_with(header))
    });
    assert_eq!(
        other, None,
        "a request that is not an ordinary menu request"
    );
    // No teleport either: the player stood on the giver's content row.
    assert_eq!(
        Some((client.at.zone_id, client.at.position)),
        shipped.npcs.location(shipped.records[&quest].giver_npc_id)
    );
}

#[test]
fn the_enabled_set_is_the_shipped_one() {
    let shipped = shipped();
    let enabled = shipped.enabled();
    assert!(
        enabled.len() >= SHIPPED_ENABLED,
        "the production loader enables {} quests; the T384 tree shipped {SHIPPED_ENABLED}",
        enabled.len()
    );
    // `from_split_content` refuses a quest outside the jobs.json union; this
    // repeats the rule for the enabled set with the production row type.
    let jobs: VersionedFile<Job> =
        serde_json::from_value(read_json(&content_dir().join("jobs.json")))
            .expect("jobs.json decodes");
    let listed: BTreeSet<u32> = jobs
        .records
        .iter()
        .flat_map(|job| job.quest_ids.iter().copied())
        .collect();
    let orphans: Vec<u32> = enabled
        .iter()
        .copied()
        .filter(|quest| !listed.contains(quest))
        .collect();
    assert!(orphans.is_empty(), "enabled quests in no job: {orphans:?}");
    let no_giver: Vec<u32> = enabled
        .iter()
        .copied()
        .filter(|quest| {
            shipped
                .engine
                .giver_npc_id(*quest)
                .and_then(|giver| shipped.giver(CHARACTER, giver))
                .is_none()
        })
        .collect();
    assert!(
        no_giver.is_empty(),
        "enabled quests without a placed, drawable giver: {no_giver:?}"
    );
    println!("enabled quests (production loader): {}", enabled.len());
}
