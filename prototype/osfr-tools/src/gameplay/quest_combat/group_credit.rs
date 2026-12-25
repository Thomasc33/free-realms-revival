//! PB2: quest credit a group shares. The one call is in `npc_quest_event` (`credit`): an event
//! this player earned that a group shares waits in the ledger until the host hands it to every
//! eligible member (`take_group_credits`; who is eligible is `group_play.rs`), and that member's
//! own quests count it through `receive_group_credit` exactly as if earned there. A received
//! credit is never offered again, and each member gets each offered event once.
//!
//! | Event | Shared |
//! |---|---|
//! | `Kill` in a battle or dungeon run (`fight` set) | always: the shared arena credits only the killer. An open-world kill is not offered: the shared field already credits group members in reach (`FieldSim::party_near`), so it would count twice |
//! | `CollectNode` | shared unless the member's own escort must do the collection |
//! | `FightGoal`, `Freed` | always: a fight goal or a captive one member advanced |
//! | `VisitPosition` | only when it moved this player's own step ("reaches an objective"); every move raises one |
//!
//! A new objective kind joins by adding its event to `shared`.
use super::*;
use crate::quest_engine::{QuestEngine, QuestOutcome};
use crate::gameplay::quest_pickups::personal_node;

/// (R) Most credits that wait for one host tick; the oldest are kept.
const MAX_PENDING: usize = 32;

#[derive(Clone, Debug, Default)]
pub(in crate::gameplay) struct Ledger {
    pending: Vec<QuestEvent>,
    receiving: bool,
    /// What this player did since the host's last tick, for the realm's boards and goals.
    deeds: Vec<crate::realm_events::Done>,
    /// One private roll per dead actor in this run, even after collection.
    bag_rolls: BTreeSet<u64>,
}

/// `Some(true)`: shared whenever earned; `Some(false)`: only when it moved this player's step.
fn shared(event: &QuestEvent) -> Option<bool> {
    match event {
        QuestEvent::Kill { fact } => fact.fight.map(|_| true),
        QuestEvent::CollectNode { node_type } if personal_node(node_type) => None,
        QuestEvent::CollectNode { .. }
        | QuestEvent::FightGoal { .. }
        | QuestEvent::Freed { .. } => Some(true),
        QuestEvent::VisitPosition { .. } => Some(false),
        _ => None,
    }
}

/// Count `event` for this player and keep a copy for the group when it is shared.
pub(in crate::gameplay) fn credit(
    engine: &mut QuestEngine,
    event: QuestEvent,
    ledger: &mut Option<Box<Ledger>>,
) -> io::Result<QuestOutcome> {
    // Retry reuses the instance id and actor GUIDs but starts a fresh fight.
    if matches!(event, QuestEvent::EnterFight { .. }) && let Some(ledger) = ledger {
        ledger.bag_rolls.clear();
    }
    let receiving = ledger.as_ref().is_some_and(|l| l.receiving);
    let copy = (!receiving)
        .then(|| shared(&event).map(|always| (always, event.clone())))
        .flatten();
    let result = engine.on_event(event)?;
    if let Some((_, event)) = copy.filter(|(always, _)| *always || result.changed) {
        let ledger = ledger.get_or_insert_with(Box::default);
        if ledger.pending.len() < MAX_PENDING {
            ledger.pending.push(event);
        }
    }
    Ok(result)
}

impl Gameplay {
    /// Keep `event` for the realm's boards and goals (`crate::realm_events`), if they count it.
    pub(in crate::gameplay) fn note_deed(&mut self, event: &QuestEvent) {
        if let Some(done) = crate::realm_events::Done::of(event) {
            let ledger = self.group_credit.get_or_insert_with(Box::default);
            if ledger.deeds.len() < MAX_PENDING {
                ledger.deeds.push(done);
            }
        }
    }

    pub fn take_deeds(&mut self) -> Vec<crate::realm_events::Done> {
        (self.group_credit.as_mut()).map_or_else(Vec::new, |l| std::mem::take(&mut l.deeds))
    }

    /// PB2: the shared credits this player earned since the last call, emptied (the host's tick).
    pub fn take_group_credits(&mut self) -> Vec<QuestEvent> {
        (self.group_credit.as_mut()).map_or_else(Vec::new, |l| std::mem::take(&mut l.pending))
    }

    /// The job a kill or a rescue counts for: this player's active one, 0 for none.
    pub(in crate::gameplay) fn credited_job(&self) -> u32 {
        self.active_profile().and_then(|p| u32::try_from(p).ok()).unwrap_or(0)
    }

    /// PB2: another member's credit, counted by this player's own quests as if earned here. A
    /// kill is this player's: their job, never solo, without the killer's ability or item, and
    /// it rolls this player's own quest drops. For a shared kill the host lends
    /// the current roster, not the member's last snapshot of the enemies.
    pub fn receive_group_credit(
        &mut self,
        event: QuestEvent,
        arena: Option<&SharedArena>,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if matches!(&event, QuestEvent::CollectNode { node_type } if personal_node(node_type)) {
            return Ok(out);
        }
        self.group_credit.get_or_insert_with(Box::default).receiving = true;
        let result = match event {
            QuestEvent::Kill { mut fact } => {
                fact.solo = false;
                fact.job = self.credited_job();
                (fact.ability, fact.item) = (None, None);
                if let (Some(arena), Some(engine), Some(ledger)) =
                    (arena, &mut self.encounter, &mut self.group_credit)
                    && !ledger.bag_rolls.contains(&fact.guid)
                    && let Some(replies) = engine.shared_item_bag(&fact, arena)
                {
                    ledger.bag_rolls.insert(fact.guid);
                    out.replies = replies;
                    out.changed = true;
                }
                // The host discards an unchanged staged member before the next pet tick.
                let before = self.pets.earn_count("kill");
                let result = self.credit_kill(fact, arena, &mut out);
                out.changed |= self.pets.earn_count("kill") != before;
                result
            }
            QuestEvent::Freed { actor_kind_id, guid, .. } => {
                let job = self.credited_job();
                self.npc_quest_event(QuestEvent::Freed { actor_kind_id, guid, job }, &mut out)
            }
            other => self.npc_quest_event(other, &mut out),
        };
        if let Some(ledger) = &mut self.group_credit {
            ledger.receiving = false;
        }
        result.map(|()| out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::t013_objective_events::{game, install};
    use super::*;
    use crate::encounter::{KillFact, Rank};
    use crate::quest_engine::ObjectiveKind;

    const TROLL: u32 = 940_203;

    fn kill(fight: Option<u32>) -> QuestEvent {
        QuestEvent::Kill {
            fact: KillFact {
                kind: TROLL,
                guid: 77,
                rank: Rank::Normal,
                tags: Vec::new(),
                zone: 0,
                area: None,
                fight,
                solo: true,
                job: 43,
                ability: Some(62_019),
                item: None,
            },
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

    fn with_kill_step() -> Gameplay {
        let mut game = game();
        install(
            &mut game,
            ObjectiveKind::KillActorKind {
                actor_kind_id: TROLL,
            },
            5,
        );
        game
    }

    #[test]
    fn a_battle_kill_is_offered_once_and_an_open_world_kill_is_not() {
        let mut game = with_kill_step();
        let mut out = Outcome::default();
        game.npc_quest_event(kill(Some(12_520)), &mut out).unwrap();
        game.npc_quest_event(kill(None), &mut out).unwrap();
        assert_eq!(count(&game), 2, "both count for the killer");
        let offered = game.take_group_credits();
        assert_eq!(
            offered,
            vec![kill(Some(12_520))],
            "only the battle kill is shared"
        );
        assert!(game.take_group_credits().is_empty(), "taken once");
    }

    #[test]
    fn a_received_credit_counts_for_the_member_and_is_never_offered_again() {
        let mut member = with_kill_step();
        member.receive_group_credit(kill(Some(12_520)), None).unwrap();
        assert_eq!(
            count(&member),
            1,
            "the member's step counts the shared kill"
        );
        assert!(
            member.take_group_credits().is_empty(),
            "no echo back to the group"
        );
        // The member's own later kill is offered as usual.
        let mut out = Outcome::default();
        member
            .npc_quest_event(kill(Some(12_520)), &mut out)
            .unwrap();
        assert_eq!(member.take_group_credits().len(), 1);
    }

    #[test]
    fn a_shared_arena_kill_marks_pet_progress_for_save_without_a_quest() {
        let mut member = game();
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        member.pets = member.pets.with_earn_rules_in(&directory);
        let out = member.receive_group_credit(kill(Some(12_520)), None).unwrap();
        assert!(out.changed, "the host must keep the staged member");
        assert_eq!(member.pets.earn_count("kill"), 1);
        assert!(member.take_group_credits().is_empty());
    }

    #[test]
    fn a_collected_quest_node_is_shared_and_counts_on_the_members_step() {
        let node = || QuestEvent::CollectNode {
            node_type: "frost_lily".into(),
        };
        let mut picker = game();
        install(
            &mut picker,
            ObjectiveKind::CollectNode {
                node_type: "frost_lily".into(),
            },
            3,
        );
        picker
            .npc_quest_event(node(), &mut Outcome::default())
            .unwrap();
        let offered = picker.take_group_credits();
        assert_eq!(offered, vec![node()]);
        let mut member = game();
        install(
            &mut member,
            ObjectiveKind::CollectNode {
                node_type: "frost_lily".into(),
            },
            3,
        );
        let out = member.receive_group_credit(offered[0].clone(), None).unwrap();
        assert!(out.changed, "the member's progress is saved");
        assert_eq!(count(&member), 1);
    }

    #[test]
    fn another_member_cannot_advance_a_personal_dungeon_interaction() {
        let base = game();
        for key in [
            "quest-cray-eggs-q3090030",
            "quest-animal-cage-q3010021",
            "quest-ruthenium-q3010032",
            "quest-injured-bixie-q3090002",
            "quest-wounded-chugawug-q3090032",
            "quest-weapon-crate-q3090032",
            "quest-spider-cage-q3958550",
            "quest-sleepy-spider-q3958551",
            "quest-tanglewood-axes",
            "quest-kluggenkrush-stash",
            "quest-vale-strange-artifact",
            "quest-temple-precursor-artifact",
            "quest-temple-boril-greybeard",
        ] {
            let mut member = base.clone();
            install(&mut member, ObjectiveKind::CollectNode { node_type: key.into() }, 2);
            let event = QuestEvent::CollectNode { node_type: key.into() };
            member.npc_quest_event(event.clone(), &mut Outcome::default()).unwrap();
            assert_eq!(count(&member), 1, "{key}");
            assert!(member.take_group_credits().is_empty(), "{key}");
            assert!(!member.receive_group_credit(event, None).unwrap().changed, "{key}");
            assert_eq!(count(&member), 1, "a party event cannot bypass {key}");
        }
    }

    #[test]
    fn a_shared_rescue_counts_with_the_members_own_job() {
        let own = game().credited_job();
        let rescuer = own + 1;
        for (needed, counted) in [(own, 1), (rescuer, 0)] {
            let mut member = game();
            let step = ObjectiveKind::FreeCaptive {
                guid: 0,
                actor_kind_id: Some(TROLL),
                job: Some(needed),
            };
            install(&mut member, step, 2);
            let freed = QuestEvent::Freed { actor_kind_id: TROLL, guid: 5, job: rescuer };
            member.receive_group_credit(freed, None).unwrap();
            assert_eq!(count(&member), counted, "the step asks for job {needed}");
        }
    }

    #[test]
    fn a_member_on_another_step_gets_nothing() {
        let mut member = game();
        install(
            &mut member,
            ObjectiveKind::KillActorKind {
                actor_kind_id: TROLL + 1,
            },
            5,
        );
        member.receive_group_credit(kill(Some(12_520)), None).unwrap();
        assert_eq!(count(&member), 0);
    }

    #[test]
    fn a_position_is_shared_only_when_it_moved_the_players_own_step() {
        let mut game = with_kill_step();
        let visit = QuestEvent::VisitPosition {
            zone_id: 1,
            position: [0.0; 3],
        };
        game.npc_quest_event(visit, &mut Outcome::default())
            .unwrap();
        assert!(
            game.take_group_credits().is_empty(),
            "a move that counts nothing stays here"
        );
    }
}
