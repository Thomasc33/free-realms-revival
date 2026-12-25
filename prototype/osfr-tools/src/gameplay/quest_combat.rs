//! What a fight's outcome means for quests (combat design section 12). The engine reports
//! facts; this module turns each one into quest events. Moved out of
//! `Gameplay::apply_encounter` by the combat seam; piece P6 (`combat-quests`) owns this file.
//!
//! | Fact | Becomes |
//! |---|---|
//! | `KillFact` | the opening story's `Defeat`, a quest-drop roll, then `QuestEvent::Kill` |
//! | `FightFact::Used` | `QuestEvent::UseAbility` |
//! | `FightFact::Entered` | `QuestEvent::EnterFight` |
//! | `FightFact::Goal` | `QuestEvent::FightGoal` |
//! | `FightFact::Freed` | `QuestEvent::Freed` |
//! | `FightFact::Cleared` | the dungeon's first-clear achievement and per-run member coins |
//! | `FightFact::GroupCleared` | the dungeon's full-group achievement |
//! | `FightFact::Won` | `QuestEvent::CompleteDungeon` and the clear's earnings |
//! | `FightFact::Lost` | no quest credit; restore the normal combat bar after training |
//!
//! The three older lists (`defeated`, `abilities_used`, `win_completed`) carry the same events
//! and are no longer read: the engine pushes each of them together with its fact
//! (`record_kill`, `job_ability`, `win_run`), so reading both would count twice.
use super::*;
use crate::encounter::{FightFact, KillFact, QuestPickup, SharedArena};
use crate::quest_engine::QuestEvent;

pub(super) mod group_credit;

/// (R) Local copy: no recovered client locale row names a quest drop the bag could not take.
const QUEST_DROP_BAG_FULL: &str =
    "Your bag is full. Make room, then defeat another to collect that quest item.";

impl Gameplay {
    /// Credit one encounter outcome's combat to the opening story, NPC quests and earnings.
    pub(super) fn credit_combat(
        &mut self,
        _defeated: Vec<i32>,
        _abilities_used: Vec<(i32, Option<u32>)>,
        _win_completed: Option<u32>,
        kills: Vec<KillFact>,
        facts: Vec<FightFact>,
        out: &mut Outcome,
    ) -> io::Result<()> {
        // A lethal cast must open the defeat step before that same blow's kill.
        // Use only the authoritative facts, never the duplicate compatibility list.
        self.emit_ability_uses(facts.iter().filter_map(|fact| match *fact {
            FightFact::Used { ability, on_kind } => Some((ability, on_kind)),
            _ => None,
        }), out)?;
        for kill in kills {
            self.credit_kill(kill, None, out)?;
        }
        for fact in facts {
            if let FightFact::Won { fight } | FightFact::Lost { fight } = fact
                && let Some(engine) = &mut self.encounter
            {
                engine.retain_quest_pickups(|_, _, _| false, &mut out.replies);
                // A direct leave already restores the bar on the zoning path.
                if engine.state().active.is_some() && let Some(quest) = self.training_quest(fight) {
                    self.clear_training_bar(quest, out)?;
                }
            }
            match fact {
                FightFact::Used { .. } => {}
                FightFact::Entered { fight } => {
                    self.npc_quest_event(QuestEvent::EnterFight { fight_id: fight }, out)?;
                }
                FightFact::Goal {
                    fight,
                    goal,
                    done,
                    of,
                } => {
                    // A goal with no size or no name counts nothing; never an error the
                    // session would see.
                    if of != 0 && crate::content::valid_fight_goal(&goal) {
                        self.npc_quest_event(
                            QuestEvent::FightGoal {
                                fight_id: fight,
                                goal,
                                done,
                                of,
                            },
                            out,
                        )?;
                    }
                }
                FightFact::Freed { kind, guid } => {
                    if kind != 0 || guid != 0 {
                        self.npc_quest_event(
                            QuestEvent::Freed {
                                actor_kind_id: kind,
                                guid,
                                job: self.credited_job(),
                            },
                            out,
                        )?;
                    }
                }
                FightFact::Cleared { fight } => {
                    // A fresh clear per participant, not the first-ever trophy or the
                    // exit wheel. A returning player's completed HUD emits no clear.
                    let coins = self.achievement_bindings.member_coins_for_fight(fight);
                    if coins > 0 && self.game_rules.membership.is_active_at(current_unix_seconds()) {
                        let bonus = crate::encounter::EncounterReward { coins, ..Default::default() };
                        if let Some((paid, _)) = self.apply_encounter_reward(bonus, out)?
                            && let Some(engine) = self.encounter.as_mut()
                        {
                            engine.record_paid_coins(0, paid);
                        }
                    }
                    let events = self.achievement_events_for(&QuestEvent::CompleteDungeon {
                        encounter_id: fight,
                    });
                    self.apply_achievement_events(events, out);
                }
                FightFact::GroupCleared { fight } => {
                    let dungeon = self.achievement_bindings.dungeon_for_fight(fight);
                    if let Some(key) = dungeon.map(|name| format!("group_clear:{name}")) {
                        self.achievement_event(&key, 1, out);
                    }
                }
                FightFact::Won { fight } => {
                    self.npc_quest_event(
                        QuestEvent::CompleteDungeon {
                            encounter_id: fight,
                        },
                        out,
                    )?;
                    // T229: the win transition (once per run, with the win grants) is the clear.
                    self.pay_earned_station_cash(EarnSource::DungeonClear { id: fight }, out)?;
                }
                FightFact::Lost { .. } => {}
            }
        }
        Ok(())
    }

    /// One credited kill. `record_kill` never reports kind 0.
    fn credit_kill(
        &mut self,
        kill: KillFact,
        arena: Option<&SharedArena>,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if let Ok(definition_id) = i32::try_from(kill.kind) {
            let result = self
                .opening_mut()?
                .on_event(OpeningEvent::Defeat { definition_id })?;
            self.apply_opening(result, out)?;
        }
        // The drop is rolled before the kill is counted: a kill that finishes "defeat five"
        // and opens "collect five" was made before the collect step, so it drops nothing.
        self.quest_drops(&kill, arena, out)?;
        // Ticks and requests both report kills here; `npc_quest_event` registers any goal
        // this defeat opened before the outcome is returned.
        self.npc_quest_event(QuestEvent::Kill { fact: kill }, out)
    }

    /// Roll this kill's quest drops for the steps that are open right now. A catalogued item
    /// goes into the bag, where the bag change credits the step like any other pickup; an
    /// uncatalogued item credits directly unless it has a physical pickup.
    fn quest_drops(
        &mut self,
        kill: &KillFact,
        arena: Option<&SharedArena>,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let (Some(encounter), Some(quests)) = (&mut self.encounter, &self.npc_quests) else {
            return Ok(());
        };
        let dropped =
            encounter.roll_quest_drops(kill, |quest, item| quests.wants_quest_drop(quest, item));
        for (quest, item_id) in dropped {
            // Return to Sender: Global.Text 384287/384291 describe a death
            // proc, 384286 the separate pickup. The kill never counts as both.
            if (quest, item_id) == (3_957_502, 96_000_002) {
                let pickup = QuestPickup {
                    quest,
                    item: item_id,
                    model: 27,
                    name: 46_768,
                    effect: 5_192,
                };
                // Even if this is a shared kill with no other journal change,
                // the host must install the staged member's private ground actor.
                out.changed |= self.encounter_mut()?.place_quest_pickup(
                    kill, arena, pickup, &mut out.replies,
                );
            } else if !self.inventory.has_definition(item_id) {
                self.npc_quest_event(
                    QuestEvent::CollectItem {
                        item_id,
                        quantity: 1,
                    },
                    out,
                )?;
            } else if self.inventory.accepts_reward_bundle(&[(item_id, 1)]) {
                self.grant_reward(0, &[(item_id, 1)], out)?;
            } else {
                out.replies.push(chat::system(QUEST_DROP_BAG_FULL));
            }
        }
        Ok(())
    }
}

impl Gameplay {
    /// Personal drops use 26/8 like a quest node, but a CollectItem event,
    /// not the party-wide CollectNode event. A coin pile falls through.
    pub(super) fn pick_up_quest_drop(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        target: u64,
    ) -> io::Result<Option<Outcome>> {
        use crate::harvest_nodes::Denied;
        let Some(pickup) = self.encounter.as_ref().and_then(|e| e.quest_pickup(target, character))
        else {
            return Ok(None);
        };
        npc_interaction::decode_npc_interact_26_8(inner)
            .map_err(|_| invalid("invalid quest drop interaction request"))?;
        let mut out = Outcome::default();
        let admitted = pickup.and_then(|(quest, item)| {
            if self.busy_except(occupation::Occupation::Encounter) {
                return Err(Denied::Busy);
            }
            self.npc_quests.as_ref()
                .filter(|q| q.state().character_id == character.guid && q.wants_quest_drop(quest, item))
                .map(|_| item)
                .ok_or(Denied::NotNeeded)
        });
        match admitted {
            Err(denied) => out.replies.push(chat::system(&denied.message())),
            Ok(item_id) => {
                let mut staged = self.clone();
                staged.encounter_mut()?.retain_quest_pickups(
                    |guid, _, _| guid != target, &mut out.replies,
                );
                staged.npc_quest_event(QuestEvent::CollectItem { item_id, quantity: 1 }, &mut out)?;
                *self = staged;
            }
        }
        Ok(Some(out))
    }
}

/// Facts the fight engine does not report yet (`ability`, `item`, `area`, fight goals, freed
/// captives) have no request path to walk, so these tests hand them to `credit_combat`, the
/// one place every outcome's facts arrive. The kinds a request can reach today are walked in
/// `tests/quest_combat_steps.rs` and `tests/quest_drops.rs`.
#[cfg(test)]
mod tests {
    use super::super::t013_objective_events::{game, install};
    use super::*;
    use crate::encounter::Rank;
    use crate::quest_engine::{KillRule, ObjectiveKind};

    const TROLL: u32 = 940_203;
    const FIGHT: u32 = 12_520;

    fn kill(kind: u32) -> KillFact {
        KillFact {
            kind,
            guid: 77,
            rank: Rank::Normal,
            tags: Vec::new(),
            zone: 0,
            area: None,
            fight: None,
            solo: true,
            job: 43,
            ability: None,
            item: None,
        }
    }

    fn count(game: &Gameplay) -> u32 {
        game.npc_quests
            .as_ref()
            .unwrap()
            .progress(1)
            .unwrap()
            .counts[0]
    }

    fn credit(game: &mut Gameplay, kills: Vec<KillFact>, facts: Vec<FightFact>) -> u32 {
        game.credit_combat(
            Vec::new(),
            Vec::new(),
            None,
            kills,
            facts,
            &mut Outcome::default(),
        )
        .unwrap();
        count(game)
    }

    fn with_rule(rule: KillRule, required: u32) -> Gameplay {
        let mut game = game();
        install(&mut game, ObjectiveKind::Kill { rule }, required);
        game
    }

    #[test]
    fn a_kill_with_the_named_ability_item_or_area_counts_and_others_do_not() {
        let cases: [(KillRule, fn(&mut KillFact)); 3] = [
            (
                KillRule {
                    kinds: vec![TROLL],
                    ability: Some(62_019),
                    ..Default::default()
                },
                |fact| fact.ability = Some(62_019),
            ),
            (
                KillRule {
                    kinds: vec![TROLL],
                    item: Some(11_002),
                    ..Default::default()
                },
                |fact| fact.item = Some(11_002),
            ),
            (
                KillRule {
                    area: Some(314),
                    ..Default::default()
                },
                |fact| fact.area = Some(314),
            ),
        ];
        for (rule, meet) in cases {
            let mut game = with_rule(rule, 2);
            assert_eq!(
                credit(&mut game, vec![kill(TROLL)], vec![]),
                0,
                "plain kill"
            );
            let mut met = kill(TROLL);
            meet(&mut met);
            assert_eq!(credit(&mut game, vec![met], vec![]), 1, "the condition met");
        }
    }

    #[test]
    fn bat_cave_score_separates_paid_piles_member_grant_and_wheel_without_repaying() {
        use crate::encounter::{EncounterReward, director::RunSave};
        use crate::game_rules::MembershipState;

        let mut game = game();
        let content = crate::content::bundled_content();
        let mut engine = EncounterEngine::load(&content, None).unwrap();
        engine.load_field_battles(&content.join("field_battles.json")).unwrap();
        engine.set_player_guid(77);
        engine.set_player_job(2, 20);
        let home = CharacterState { guid: 77, zone_id: 0, position: [0.; 3], rotation: [0., 0., 1.] };
        game.encounter = Some(engine);
        for (member, piles) in [(true, 2_u32), (false, 0), (true, 0)] {
            game.game_rules.membership = MembershipState::new(member, None);
            let engine = game.encounter.as_mut().unwrap();
            engine.begin(14044, home.clone(), 2).unwrap();
            engine.on_zone_ready(2, 2000).unwrap();
            let before = game.inventory.state().coins;
            for pile in 0..piles {
                let pickup = EncounterReward {
                    coins: 21, coin_pickup: Some((900 + u64::from(pile), 77)), ..Default::default()
                };
                game.apply_encounter(EncounterOutcome {
                    rewards: vec![pickup], ..Default::default()
                }, &mut Outcome::default()).unwrap();
            }
            let mut out = Outcome::default();
            let mut win = EncounterOutcome {
                rewards: vec![EncounterReward { coins: 49, victory_wheel_coins: Some(49), ..Default::default() }],
                facts: vec![FightFact::Cleared { fight: 14044 }],
                ..Default::default()
            };
            if piles > 0 {
                // The regular cave route settles the purse before the door is used.
                game.apply_encounter(EncounterOutcome {
                    facts: std::mem::take(&mut win.facts), ..Default::default()
                }, &mut out).unwrap();
                let active = game.encounter.as_ref().unwrap().state().active.as_ref().unwrap();
                let saved = active.run_save.as_ref().unwrap();
                let wire = serde_json::to_value(saved).unwrap();
                assert_eq!(wire["fight"], 14044);
                assert_eq!(&serde_json::from_value::<RunSave>(wire).unwrap(), saved.as_ref());
            }
            game.apply_encounter(win, &mut out).unwrap();
            let member_coins = if member { 100 } else { 0 };
            assert_eq!(game.inventory.state().coins, before + piles * 21 + member_coins + 49);
            let mut cards = out.replies.iter().filter(|p| p.starts_with(&[39, 0, 68]));
            if member {
                let card = cards.next().unwrap();
                assert_eq!(u32::from_le_bytes(card[41..45].try_into().unwrap()), piles * 21);
                assert_eq!(u32::from_le_bytes(card[110..114].try_into().unwrap()), 100);
                assert_eq!(u32::from_le_bytes(card[179..183].try_into().unwrap()), 49);
            }
            assert!(cards.next().is_none());
            game.encounter.as_mut().unwrap().exit().unwrap();
        }
    }

    #[test]
    fn member_purse_uses_the_live_account_at_clear_not_the_exit_or_first_trophy() {
        use crate::game_rules::MembershipState;

        let mut game = game();
        let mut deliver = |membership, fact, expected| {
            game.game_rules.membership = membership;
            let before = game.inventory.state().coins;
            let mut out = Outcome::default();
            game.apply_encounter(EncounterOutcome {
                facts: vec![fact], ..Default::default()
            }, &mut out).unwrap();
            let balances: Vec<_> = out.replies.iter().filter(|p| p.starts_with(&[38, 0, 19, 0]))
                .map(|p| u32::from_le_bytes(p[4..8].try_into().unwrap())).collect();
            assert_eq!(game.inventory.state().coins, before + expected);
            if expected > 0 {
                assert!(out.changed);
                assert_eq!(balances, [before + expected]);
            } else {
                assert!(balances.is_empty());
            }
        };
        let member = MembershipState::new(true, None);
        let clear = FightFact::Cleared { fight: 14044 };
        deliver(MembershipState::new(false, None), clear.clone(), 0);
        deliver(MembershipState::new(true, Some(1)), clear.clone(), 0);
        deliver(member, FightFact::Lost { fight: 14044 }, 0);
        deliver(member, clear.clone(), 100);
        deliver(member, FightFact::Won { fight: 14044 }, 0);
        deliver(member, clear, 100);
        let azure = FightFact::Cleared { fight: 14075 };
        deliver(MembershipState::new(false, None), azure.clone(), 0);
        deliver(member, azure, 255);
        deliver(member, FightFact::Won { fight: 14075 }, 0);
        // OawnLys6j-o 438–440s: the VIP grant precedes the optional clear and wheel.
        let mugwort = FightFact::Cleared { fight: 14023 };
        deliver(MembershipState::new(false, None), mugwort.clone(), 0);
        deliver(member, mugwort, 264);
        deliver(member, FightFact::Won { fight: 14023 }, 0);
        for (fight, coins) in [(14082, 37), (14083, 22)] {
            deliver(MembershipState::new(false, None), FightFact::Cleared { fight }, 0);
            deliver(member, FightFact::Cleared { fight }, coins);
            deliver(member, FightFact::Won { fight }, 0);
        }
        // Sheep Watch clears under the dungeon id, not its legacy credit id.
        deliver(member, FightFact::Cleared { fight: 13041 }, 51);
        deliver(member, FightFact::Cleared { fight: 12350 }, 0);
    }

    #[test]
    fn member_purse_cannot_overflow_the_wallet_or_cancel_the_clear() {
        let mut game = game();
        game.game_rules.membership = crate::game_rules::MembershipState::new(true, None);
        let cap = i32::MAX as u32;
        game.inventory.grant_coins(cap - game.inventory.state().coins).unwrap();
        let mut out = Outcome::default();
        game.apply_encounter(EncounterOutcome {
            facts: vec![FightFact::Cleared { fight: 13003 }], ..Default::default()
        }, &mut out).unwrap();
        assert_eq!(game.inventory.state().coins, cap);
        assert!(!out.replies.iter().any(|p| p.starts_with(&[38, 0, 19, 0])));
        assert!(out.replies.iter().any(|p| p.starts_with(&[150, 0, 3, 0, 0, 0])));
    }

    #[test]
    fn the_older_lists_are_not_read_so_nothing_counts_twice() {
        let mut game = game();
        install(
            &mut game,
            ObjectiveKind::KillActorKind {
                actor_kind_id: TROLL,
            },
            5,
        );
        // The engine fills `defeated` and `kills` together: one kill is one count.
        game.credit_combat(
            vec![TROLL as i32],
            Vec::new(),
            None,
            vec![kill(TROLL)],
            Vec::new(),
            &mut Outcome::default(),
        )
        .unwrap();
        assert_eq!(count(&game), 1);
        // A list entry without its fact is not a kill any more.
        game.credit_combat(
            vec![TROLL as i32],
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            &mut Outcome::default(),
        )
        .unwrap();
        assert_eq!(count(&game), 1);
    }

    fn goal(done: u32, of: u32) -> FightFact {
        FightFact::Goal {
            fight: FIGHT,
            goal: "hold".into(),
            done,
            of,
        }
    }

    fn with_fight_goal(required: u32) -> Gameplay {
        let mut game = game();
        install(
            &mut game,
            ObjectiveKind::FightGoal {
                fight_id: FIGHT,
                goal: "hold".into(),
            },
            required,
        );
        game
    }

    #[test]
    fn a_counted_fight_goal_follows_the_fights_own_counter() {
        // "Defend Darkthorne from the Gloam 0/3".
        let mut game = with_fight_goal(3);
        assert_eq!(credit(&mut game, vec![], vec![goal(1, 3)]), 1);
        assert_eq!(
            credit(&mut game, vec![], vec![goal(1, 3)]),
            1,
            "a repeat is no count"
        );
        let other = FightFact::Goal {
            fight: FIGHT,
            goal: "escort".into(),
            done: 3,
            of: 3,
        };
        assert_eq!(credit(&mut game, vec![], vec![other]), 1, "another goal");
        let elsewhere = FightFact::Goal {
            fight: FIGHT + 1,
            goal: "hold".into(),
            done: 3,
            of: 3,
        };
        assert_eq!(
            credit(&mut game, vec![], vec![elsewhere]),
            1,
            "another fight"
        );
        // A lost fight starts its counter again; the step keeps what it had.
        assert_eq!(
            credit(&mut game, vec![], vec![FightFact::Lost { fight: FIGHT }]),
            1
        );
        assert_eq!(credit(&mut game, vec![], vec![goal(1, 3)]), 1);
        assert_eq!(credit(&mut game, vec![], vec![goal(2, 3), goal(3, 3)]), 3);
    }

    #[test]
    fn a_small_fight_goal_counts_once_each_time_it_is_finished() {
        // "Survive the ambush" three times: the fight's goal is 1 of 1 per run.
        let mut game = with_fight_goal(3);
        assert_eq!(
            credit(&mut game, vec![], vec![goal(0, 1)]),
            0,
            "not finished"
        );
        assert_eq!(credit(&mut game, vec![], vec![goal(1, 1)]), 1);
        assert_eq!(credit(&mut game, vec![], vec![goal(1, 1)]), 2);
        // A malformed fact counts nothing and is not an error.
        assert_eq!(credit(&mut game, vec![], vec![goal(1, 0)]), 2);
    }

    #[test]
    fn a_guarded_captive_is_refused_on_a_click_and_credited_when_freed() {
        const CAPTIVE: u64 = 100_000_777_001;
        let mut game = game();
        install(
            &mut game,
            ObjectiveKind::FreeCaptive {
                guid: CAPTIVE,
                actor_kind_id: None,
                job: None,
            },
            1,
        );
        // The click itself (what an accepted menu interaction raises) frees nobody while the
        // guards stand: only the fight can say the captive is free.
        game.npc_quest_event(
            QuestEvent::InteractNpc { npc_id: CAPTIVE },
            &mut Outcome::default(),
        )
        .unwrap();
        assert_eq!(count(&game), 0, "a click on a guarded captive is refused");
        let other = FightFact::Freed {
            kind: TROLL,
            guid: CAPTIVE + 1,
        };
        assert_eq!(credit(&mut game, vec![], vec![other]), 0, "another captive");
        let freed = FightFact::Freed {
            kind: TROLL,
            guid: CAPTIVE,
        };
        assert_eq!(credit(&mut game, vec![], vec![freed]), 1);
    }

    #[test]
    fn captives_of_a_kind_are_counted_one_per_freed_actor() {
        let mut game = game();
        install(
            &mut game,
            ObjectiveKind::FreeCaptive {
                guid: 0,
                actor_kind_id: Some(TROLL),
                job: None,
            },
            2,
        );
        let freed = |kind, guid| FightFact::Freed { kind, guid };
        assert_eq!(credit(&mut game, vec![], vec![freed(TROLL + 1, 5)]), 0);
        assert_eq!(
            credit(&mut game, vec![], vec![freed(TROLL, 5), freed(TROLL, 6)]),
            2
        );
        // "As a warrior, rescue": the rescuer's job counts, not only the captive.
        let playing = game.credited_job();
        for (job, counted) in [(playing + 1, 0), (playing, 1)] {
            let rescue = ObjectiveKind::FreeCaptive {
                guid: 0,
                actor_kind_id: Some(TROLL),
                job: Some(job),
            };
            install(&mut game, rescue, 2);
            assert_eq!(credit(&mut game, vec![], vec![freed(TROLL, 5)]), counted, "job {job}");
        }
    }

    #[test]
    fn a_freed_content_actor_finishes_a_plain_interact_step_on_it() {
        let mut game = game();
        install(&mut game, ObjectiveKind::InteractNpc { npc_id: 4_242 }, 1);
        let freed = FightFact::Freed {
            kind: TROLL,
            guid: 4_242,
        };
        assert_eq!(credit(&mut game, vec![], vec![freed]), 1);
    }
}
