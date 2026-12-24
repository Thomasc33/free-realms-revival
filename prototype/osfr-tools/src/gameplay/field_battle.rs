//! Field-battle start screen, prize preflight and arena entry.
//!
//! Every production starter (client Go, activity portal, developer command and
//! the balance simulator) asks this module before the encounter, inventory or
//! open start screen can change.

use super::*;

#[cfg(test)]
mod rehearsal_tests;

/// (R) Local copy: no recovered client locale row exists for this refusal.
pub(super) const UNAVAILABLE_BATTLE_PRIZE: &str =
    "This battle is unavailable because one of its rewards cannot be granted.";

/// The client's own advice to a player without a fighting job (Global.Text 76893).
const NO_COMBAT_JOB: i32 = 76893;

/// Result of a production field-battle start attempt.
pub(super) enum BattleStart {
    Started,
    /// A previewed prize cannot resolve against this save's item catalogue.
    Unavailable,
    /// FRX-7: the battle stands only during an event that is not running; the player's line.
    Closed(String),
    /// The encounter engine refused the start (busy, level or content state).
    Refused(io::Error),
}

impl BattleStart {
    /// The activity portal's chat line for a start that did not happen.
    pub(super) fn portal_refusal(&self) -> Option<&str> {
        match self {
            Self::Started => None,
            Self::Unavailable => Some(UNAVAILABLE_BATTLE_PRIZE),
            Self::Closed(line) => Some(line),
            Self::Refused(_) => Some("You cannot start that activity here."),
        }
    }
}

impl Gameplay {
    /// Studio checks this session-local counter after dispatch, including repeat starts
    /// of the same fight at the same position. Chat refusals never advance it.
    pub fn rehearsal_generation(&self) -> u64 {
        self.encounter.as_ref().map_or(0, EncounterEngine::rehearsal_generation)
    }

    pub fn in_rehearsal(&self) -> bool {
        self.encounter.as_ref().is_some_and(EncounterEngine::in_rehearsal)
    }

    pub(super) fn developer_rehearsal(
        &mut self,
        args: &[&str],
        character: &CharacterState,
        out: &mut Outcome,
    ) {
        let usage = "Usage: realm rehearsal <fight_id> <x> <y> <z> or realm rehearsal refresh <fight_id>";
        if let ["refresh", id] = args {
            let (Ok(id), Some(engine)) = (id.parse::<u32>(), self.encounter.as_mut()) else {
                out.replies.push(chat::system(usage));
                return;
            };
            match engine.refresh_rehearsal(&self.content_dir, id) {
                Ok(result) => {
                    out.replies.extend(result.replies);
                    if let Some(line) = result.feedback {
                        out.replies.push(chat::system(&line));
                    }
                }
                Err(error) => out.replies.push(chat::system(&format!("Cannot refresh: {error}"))),
            }
            return;
        }
        let parse = || {
            let [id, x, y, z] = args else { return None };
            let id = id.parse::<u32>().ok().filter(|id| (1..1 << 24).contains(id))?;
            let at = [x.parse::<f32>().ok()?, y.parse().ok()?, z.parse().ok()?];
            at.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0).then_some((id, at))
        };
        let Some((id, at)) = parse() else {
            out.replies.push(chat::system(usage));
            return;
        };
        if occupation::Occupation::ALL.iter().any(|&o| {
            o != occupation::Occupation::Encounter && self.is_occupied(o)
        }) {
            out.replies.push(chat::system("Finish the current activity before rehearsing."));
            return;
        }
        if let Some(line) = self.battle_closed(id) {
            out.replies.push(chat::system(&line));
            return;
        }
        // Job selection, the old run's exit and the new run's launch must commit together.
        let mut staged = self.clone();
        match staged.start_rehearsal(id, at, character) {
            Ok(start) => {
                *self = staged;
                out.absorb(start);
            }
            Err(error) => out.replies.push(chat::system(&format!("Cannot rehearse {id}: {error}"))),
        }
    }

    fn start_rehearsal(
        &mut self,
        id: u32,
        at: [f32; 3],
        character: &CharacterState,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        let mut profile = self.profiles()?.active();
        if !self.abilities()?.supports_basic(profile) {
            profile = self.entry_combat_job().ok_or_else(|| invalid("no combat job available"))?;
            if !self.switch_job_for_entry(profile, character, &mut out)? {
                return Err(invalid("switch to a combat job first"));
            }
        }
        let engine = self.encounter.as_mut().ok_or_else(|| unloaded("encounter"))?;
        let result = engine.rehearse(&self.content_dir, id, at, character, profile)?;
        self.apply_encounter(result, &mut out)?;
        Ok(out)
    }

    /// A field battle is playable only when every previewed prize can be
    /// granted by the loaded item catalogue and the whole previewed bundle fits
    /// this bag: individual stacks must resolve, and together the rows must not
    /// need a stack the bag has no room for.
    pub(super) fn battle_prizes_available(&self, id: u32) -> bool {
        let bundle = std::cell::RefCell::new(Vec::new());
        let rows_available = self.encounter.as_ref().is_some_and(|encounter| {
            encounter.battle_prizes_available(id, |item, quantity| {
                let accepted = self.inventory.accepts_reward(item, quantity);
                if accepted {
                    bundle.borrow_mut().push((item, quantity));
                }
                accepted
            })
        });
        rows_available && self.inventory.accepts_reward_bundle(&bundle.into_inner())
    }

    pub(super) fn quest_battle_locked(&self, battle: u32) -> bool {
        if (battle == crate::encounter::kits::PADDLES_LESSON && self.active_profile() != Some(11))
            || (battle == 14112 && self.active_profile() != Some(43))
            || (battle == 14118 && self.active_profile() != Some(12))
            || (battle == 14119 && self.active_profile() != Some(35))
        {
            return true;
        }
        let Some(engine) = self.encounter.as_ref() else { return false };
        engine.entrances().is_some_and(|table| table.entrances.iter().any(|row| {
            row.quest_gate.as_ref().is_some_and(|gate| {
                engine.entrance(row.guid).is_some_and(|(id, _)| id == battle)
                    && !gate.open(self.npc_quests.as_ref())
            })
        }))
    }

    /// FRX-7: `Some(line)` when `battle` stands only during an event that is not running now:
    /// the first `live_event` among its starter and enemies, asked through the one event gate
    /// (`event_running`). Every start route asks it: Go, the portal, `realm battle`, a group join.
    pub(super) fn battle_closed(&self, battle: u32) -> Option<String> {
        let engine = self.encounter.as_ref()?;
        if let Some((title, key)) = engine.battle_event(battle)
            && !self.event_running(key)
        {
            return Some(format!("{title} only stands during {}.", self.event_name(key)));
        }
        if self.quest_battle_locked(battle) {
            return Some("This battle is not available at your current quest step.".into());
        }
        let &(npc, _, _) = engine.quest_starters().iter().find(|row| row.2 == battle)?;
        let route = self.npc_quests.as_ref().and_then(|quests| engine.quest_route(npc, quests));
        (route != Some(battle)).then(|| "Track the quest that sends you to this battle.".into())
    }

    /// Start a battle from a production path other than the open start screen.
    /// The event and prize gates run before the encounter or inventory can change.
    pub(super) fn begin_field_battle(
        &mut self,
        battle: u32,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<BattleStart> {
        if let Some(line) = self.battle_closed(battle) {
            return Ok(BattleStart::Closed(line));
        }
        if !self.battle_prizes_available(battle) {
            return Ok(BattleStart::Unavailable);
        }
        let profile = self.profiles.as_ref().map_or(0, Profiles::active);
        let Some(encounter) = self.encounter.as_mut() else {
            return Ok(BattleStart::Refused(invalid("no encounter engine")));
        };
        if let Err(error) = encounter.prepare_fights() {
            return Ok(BattleStart::Refused(error));
        }
        match encounter.begin(battle, character.clone(), profile) {
            Ok(result) => {
                self.apply_encounter(result, out)?;
                Ok(BattleStart::Started)
            }
            Err(error) => Ok(BattleStart::Refused(error)),
        }
    }

    /// Go: 41/108 from the start card, or the client's own pick of an entrance's one-entry
    /// "Fight" menu (the straight launch of `entrances.json`).
    pub(super) fn is_battle_go(&self, inner: &[u8]) -> bool {
        self.encounter.as_ref().is_some_and(|encounter| {
            (inner.starts_with(&[41, 0, 108, 0]) && encounter.pending_battle_matches(inner))
                || encounter.entrance_picked(inner)
        })
    }

    /// (R) The job an entrance switches a player into: their highest combat job (the lowest
    /// id on a tie). The live server switched too (41/120, text 634, in capture p12); which
    /// job it chose is not known.
    fn entry_combat_job(&self) -> Option<i32> {
        let (profiles, abilities) = (self.profiles.as_ref()?, self.abilities.as_ref()?);
        (profiles.state().unlocked.iter().copied())
            .filter(|&job| abilities.supports_basic(job))
            .max_by_key(|&job| (self.job_level(job), std::cmp::Reverse(job)))
    }

    /// The 26/13 job switch, made by an entrance (`Gameplay::switch_job`). `false`: the switch
    /// was refused (its chat line is in `out`), and the caller keeps its own refusal.
    fn switch_job_for_entry(
        &mut self,
        job: i32,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        self.switch_job(job, character.guid, out)
    }

    /// Go (41/108) on the open battle start screen; client constructor
    /// 0x008b6e70 and sender 0x00938f00. Returns false when no battle is
    /// pending so the caller can use the ordinary encounter handler.
    /// Refused skirmishes dismiss the card; fixed markers can offer the same screen again.
    pub(super) fn handle_battle_go(
        &mut self,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        // Another activity owns the UI. Retire only the preview; neither 41/121 nor
        // a reopened card is safe here, even when the two instance numbers match.
        if self.activity_busy() {
            self.encounter_mut()?.cancel_battle_card();
            out.replies.push(chat::system(&crate::activity_portal::Refusal::Busy.message()));
            return Ok(true);
        }
        // The opening route that calls this always has class content loaded.
        let Some(mut profile) = self.profiles.as_ref().map(Profiles::active) else {
            return Ok(false);
        };
        let combat_job = |game: &Self, job: i32| {
            (game.abilities.as_ref()).is_some_and(|abilities| abilities.supports_basic(job))
        };
        // Read the notice before Go consumes the card. Check the level of the job we'll enter in.
        let switch = if combat_job(self, profile) {
            None
        } else {
            self.encounter.as_ref()
                .and_then(|encounter| encounter.entrance_job_notice(character.guid))
                .and_then(|notice| Some((notice, self.entry_combat_job()?)))
        };
        let entry_job = switch.as_ref().map_or(profile, |(_, job)| *job);
        let pending = (self.encounter.as_ref()).and_then(|encounter| encounter.pending_battle_id());
        let Some(battle) = self
            .encounter
            .as_mut()
            .and_then(|encounter| encounter.take_pending_battle(character.position))
        else {
            // A refused Go needs a client response or the HUD stays hidden.
            if let Some(battle) = pending {
                self.refuse_battle(battle, profile, "Move closer to the battle to start it.", out);
                return Ok(true);
            }
            return Ok(false);
        };
        if let Some(required) = self.encounter.as_ref()
            .and_then(|encounter| encounter.battle_level_refusal(battle, self.job_level(entry_job)))
        {
            let line = crate::activity_portal::Refusal::LevelTooLow(required).message();
            self.refuse_battle(battle, profile, &line, out);
            return Ok(true);
        }
        if let Some(line) = self.battle_closed(battle) {
            self.refuse_battle(battle, profile, &line, out);
            return Ok(true);
        }
        if !self.battle_prizes_available(battle) {
            self.refuse_battle(battle, profile, UNAVAILABLE_BATTLE_PRIZE, out);
            return Ok(true);
        }
        // A start the encounter would refuse (knocked out) must not leave the job switched.
        let ready = self.encounter_mut().and_then(|encounter| {
            encounter.prepare_fights()?;
            encounter.can_begin(character)
        });
        if let Err(error) = ready {
            self.refuse_battle(battle, profile, &error.to_string(), out);
            return Ok(true);
        }
        if let Some((notice, job)) = switch
            && self.switch_job_for_entry(job, character, out)?
        {
            out.replies.push(notice);
            profile = job;
        }
        if !combat_job(self, profile) {
            if self.entry_combat_job().is_some() {
                let line = "Switch to a combat job before starting a battle.";
                self.refuse_battle(battle, profile, line, out);
            } else {
                out.replies.push(chat::notice(NO_COMBAT_JOB, 0));
                self.return_battle_card(battle, profile, out);
            }
            return Ok(true);
        }
        let Some(encounter) = self.encounter.as_mut() else {
            return Ok(false);
        };
        let result = match encounter.begin(battle, character.clone(), profile) {
            Ok(result) => result,
            // A refused `begin` is a chat refusal with the
            // same screen, not a session error that ends the connection.
            Err(error) => {
                self.refuse_battle(battle, profile, &error.to_string(), out);
                return Ok(true);
            }
        };
        self.apply_encounter(result, out)?;
        Ok(true)
    }

    /// T440: the live field-battle run a group invite could point at (battle, run, title id).
    pub fn joinable_run(&self) -> Option<(u32, i32, i32)> {
        self.encounter.as_ref()?.joinable_run()
    }

    /// T440: the Go gates a group invite shares, minus the start screen and the prize preview: no
    /// busy activity, a combat job, the level floor. A knocked-out player passes; `begin` refuses it.
    fn group_battle_open(&self, battle: u32) -> bool {
        let profile = self.group_entry_job();
        !self.activity_busy()
            && self.battle_closed(battle).is_none()
            && self
                .abilities
                .as_ref()
                .is_some_and(|abilities| abilities.supports_basic(profile))
            && self.encounter.as_ref().is_some_and(|encounter| {
                encounter
                    .battle_level_refusal(battle, self.job_level(profile))
                    .is_none()
            })
    }

    /// PB2: the job a group member enters a battle in: a member who is not in a combat job goes
    /// in their best one, exactly as their own Go would switch them.
    fn group_entry_job(&self) -> i32 {
        let profile = self.profiles.as_ref().map_or(0, Profiles::active);
        if (self.abilities.as_ref()).is_some_and(|a| a.supports_basic(profile)) {
            return profile;
        }
        self.entry_combat_job().unwrap_or(profile)
    }

    /// T440: whether this player could press Go on `battle` now (the open gates and the prizes).
    pub fn can_join_group_battle(&self, battle: u32) -> bool {
        self.group_battle_open(battle) && self.battle_prizes_available(battle)
    }

    /// T440: Accept on a group invite begins the inviter's battle for this player. Every Go gate
    /// runs; an `Err` leaves `self` untouched (callers stage on a clone).
    pub fn join_group_battle(
        &mut self,
        battle: u32,
        character: &CharacterState,
    ) -> io::Result<Outcome> {
        if !self.group_battle_open(battle) {
            return Err(invalid("cannot join this battle now"));
        }
        let mut out = Outcome::default();
        let job = self.group_entry_job();
        if self.profiles.as_ref().map(Profiles::active) != Some(job)
            && !self.switch_job_for_entry(job, character, &mut out)?
        {
            return Err(invalid("cannot switch to a combat job for this battle"));
        }
        match self.begin_field_battle(battle, character, &mut out)? {
            BattleStart::Started => Ok(out),
            BattleStart::Unavailable => Err(invalid(UNAVAILABLE_BATTLE_PRIZE)),
            BattleStart::Closed(line) => Err(invalid(line)),
            BattleStart::Refused(error) => Err(error),
        }
    }

    fn refuse_battle(&mut self, battle: u32, profile: i32, message: &str, out: &mut Outcome) {
        out.replies.push(chat::system(message));
        self.return_battle_card(battle, profile, out);
    }

    fn return_battle_card(&mut self, battle: u32, profile: i32, out: &mut Outcome) {
        if let Some(encounter) = self.encounter.as_mut() {
            if let Some(terminate) = encounter.dismiss_entrance(battle) {
                out.replies.push(terminate);
            } else {
                out.replies.extend(encounter.reopen_battle_screen(battle, profile));
            }
        }
    }
}
