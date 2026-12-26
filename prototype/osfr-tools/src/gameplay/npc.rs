//! NPC interaction router: the 26/x, 45/7, 49/x, 165/x and 66/x families, NPC visibility, and the dialogue, merchant and quest-offer packet builders.
use super::npc_quests::added_npcs;
use super::*;

mod bank;
mod dressing;
mod mailbox;
mod sc_display;

const COOK_GUMBO: u32 = 3_953_323;
const HARVEST_GUMBO: u32 = 3_953_324;
const HARVEST_RESPONSE: i32 = 302;

impl Gameplay {
    pub fn exclude_startup_npcs(&mut self, actor_guids: impl IntoIterator<Item = u64>) {
        if let Some(visibility) = &mut self.npc_visibility {
            visibility.exclude_actor_guids(actor_guids);
        }
    }

    /// Whether the world table already draws this login-stream actor (same model, same spot).
    /// The table sends it after the world has loaded, with its cursor and minimap rows, and
    /// removes it with distance; the login-stream copy would be a second actor on top of it.
    pub fn draws_startup_npc(&self, npc: &crate::startup_world::NpcSpawn) -> bool {
        /// (R) Two recovered placements of one stone differ by up to 0.75 m (Wugachug,
        /// Bristlewood); no two different world actors of one model stand this close.
        const SAME_SPOT_M: f32 = 2.0;
        let [x, y, z, _] = npc.position;
        self.npc_visibility
            .as_ref()
            .is_some_and(|table| table.draws_model_near(npc.model_id, [x, y, z], SAME_SPOT_M))
    }

    pub fn update_npc_visibility(
        &mut self,
        character: &CharacterState,
    ) -> io::Result<Vec<Vec<u8>>> {
        // The shared field writer does not draw personal actors in an instance.
        let private_scene = self.shared_scene().is_some()
            || self.encounter.as_ref().is_some_and(EncounterEngine::active);
        let mut packets = self
            .npc_visibility
            .as_mut()
            .map(|visibility| visibility.update_scene(character.zone_id, character.position, private_scene))
            .unwrap_or_else(|| Ok(Vec::new()))?;
        if !packets.is_empty() {
            npc_event(serde_json::json!({
                "event": "npc_visibility",
                "zone_id": character.zone_id,
                "position": character.position,
                "added": packets.iter().filter(|p| p.starts_with(&[35, 0, 2, 0])).count(),
                "removed": packets.iter().filter(|p| p.starts_with(&[35, 0, 3, 0])).count(),
            }));
        }
        self.append_quest_markers(&mut packets);
        self.append_pending_turnin_screen(&mut packets)?;
        Ok(packets)
    }

    /// (R) Common NPC budget, computed without mutating staged Gameplay clones.
    pub fn npc_visibility_revision(&self) -> u64 {
        self.npc_visibility.as_ref().map_or(0, |v| v.revision())
    }

    /// Keep ambient speech, gestures and look-at out of this viewer's quest dialogue.
    /// A closed menu can retain its pending choice, so check the live dialogue too.
    pub fn npc_ambient(&self) -> Option<&crate::npc_ambient::NpcAmbient> {
        if self.quest_conversation.is_some()
            || self.pending_quest_choice.is_some_and(|(actor, _, _)| {
                self.npc_interaction.as_ref().is_some_and(|menu| {
                    menu.dialogue_has_row(actor, npc_interaction::goodbye_dialogue_choice())
                })
            })
        {
            return None;
        }
        self.npc_ambient.as_deref()
    }

    /// Client model of a passive content actor; excluded field actors have none.
    pub fn npc_model(&self, guid: u64) -> Option<u32> {
        self.npc_visibility.as_ref()?.model_of(guid)
    }

    /// F6: the passive actor table, read-only (the floor and pose audit reads every row).
    pub fn npc_table(&self) -> Option<&crate::world::NpcVisibility> {
        self.npc_visibility.as_ref()
    }

    /// T753: the world zone/region/place table `NpcVisibility::load` read, or `None`
    /// when the content set has no `regions.json`. The later zone slices call this.
    pub fn region_table(&self) -> Option<&crate::world_regions::RegionTable> {
        self.npc_visibility.as_ref()?.region_table()
    }

    pub fn shared_npc_view(
        &self,
        character: &CharacterState,
        fields: &[crate::world::NpcInterest],
        known: &BTreeSet<u64>,
    ) -> io::Result<(BTreeSet<u64>, Vec<Vec<u8>>)> {
        let (visible, mut packets) = self
            .npc_visibility
            .as_ref()
            .unwrap_or(&crate::world::NpcVisibility::default())
            .shared_view(character.zone_id, character.position, fields, known)?;
        packets.extend(self.marker_packets(&added_npcs(&packets), &BTreeSet::new()));
        self.append_shared_pending_end_screen(&mut packets);
        Ok((visible, packets))
    }

    /// Canonical runtime-GUID -> content-key map for a client interaction target; opening-scene
    /// actors are excluded because the opening trigger path drives them, not the NPC router. An
    /// actor sharing a world NPC's body is the world NPC unless the campaign wants it now and no
    /// world quest is waiting on it (a '?'), which both bodies used to allow side by side.
    pub(super) fn content_npc_key(&self, runtime_guid: u64) -> Option<u64> {
        self.content_npc_actor(runtime_guid).map(|(key, _)| key)
    }

    fn content_npc_actor(&self, runtime_guid: u64) -> Option<(u64, [f32; 3])> {
        let opening = self.opening.as_ref();
        let world_quest_waits = || {
            let key = self.content_key_for_turnin(runtime_guid);
            let engine = self.npc_quests.as_ref();
            key.zip(engine).is_some_and(|(key, engine)| {
                crate::quest_markers::marker_for(engine, key)
                    == Some(crate::quest_markers::QuestMarker::TurnIn)
            })
        };
        if opening.is_some_and(|o| {
            o.actors().iter().any(|a| a.guid == runtime_guid)
                && (!self.opening_twins.contains(&runtime_guid)
                    || o.wants_actor(runtime_guid) && !world_quest_waits())
        }) {
            return None;
        }
        self.npc_visibility.as_ref()?.interaction_actor(runtime_guid)
    }

    /// (R) A live activity closes ordinary regional NPC interaction. `handle_in_world_inner`
    /// reaches this router before the opening handlers' activity refusals, so the shared busy
    /// table has to hold here too. A refusal changes no menu, quest or save state.
    fn busy_interaction_refusal(&self) -> Option<Outcome> {
        // P-housing: a player inside a lot is "busy" with housing, yet the lot's own NPC (Farmer
        // Chug on the Wilds Farm) must answer; the reach check keeps every continent NPC out of
        // a house zone, so only lot NPCs get through. Any other activity (a groom on the farm)
        // still refuses, as it does in the continent.
        self.busy_outside_housing().then(|| Outcome {
            replies: vec![chat::system(
                "Finish the active activity before interacting.",
            )],
            ..Outcome::default()
        })
    }

    /// Stage one NPC service choice: clone this player's gameplay, run the choice on the
    /// clone, and commit it only when the choice reported a change. A refusal keeps the
    /// live state, including the open menu and the pending offer. L097: the Games window race
    /// and derby rows commit through it too.
    pub(super) fn commit_if_changed(
        &mut self,
        f: impl FnOnce(&mut Gameplay) -> io::Result<Outcome>,
    ) -> io::Result<Outcome> {
        let mut staged = self.clone();
        let out = f(&mut staged)?;
        if out.changed {
            *self = staged;
        }
        Ok(out)
    }

    /// Only dynamic rows can be withdrawn by 165/9. Keep the captured words and flags
    /// for each seasonal row, even when its event is closed at login. Rows that nobody can ever buy
    /// are left out, but not the bank's upgrades, which the bank sells.
    pub fn adopt_coin_store_lists(&mut self, lists: &mut crate::startup_snapshot::CoinStoreSnapshot) {
        let upgrades = self.bank_rules().map(|bank| bank.coin_store_records(self.inventory.state()));
        if let Some(shop) = self.npc_coin_shop.as_mut() {
            let mut sold = shop.sold_items();
            sold.extend(upgrades.into_iter().flatten().map(|record| record.0));
            lists.static_items.retain(|row| sold.contains(&row.id));
            lists.dynamic_items.retain(|row| sold.contains(&row.id));
            // The third word is the palette the window offers. Where the captured one is not what the
            // purchase takes, its colours would be refused.
            for row in lists.static_items.iter_mut().chain(&mut lists.dynamic_items) {
                if row.unknown_words[2] != 0 {
                    row.unknown_words[2] = shop.palette(row.id);
                }
            }
            lists.dynamic_items.extend(lists.static_items.extract_if(.., |row| {
                shop.seasonal(row.id) || crate::coin_shop::quest_stock(row.id)
            }));
            // The captured crystals have BuyDisabled but not Hidden. Leave
            // them locked until 165/9 enables them for the NPC window alone.
            for row in &mut lists.dynamic_items {
                if crate::coin_shop::quest_stock(row.id) {
                    row.unknown_flags[0] = 1;
                    row.unknown_flags[2] = 1;
                }
            }
            shop.set_store_lists(crate::coin_shop::StoreLists {
                static_ids: lists.static_items.iter().map(|entry| entry.id).collect(),
                dynamic: (lists.dynamic_items.iter())
                    .map(|entry| (entry.id, entry.unknown_words, entry.unknown_flags))
                    .collect(),
            });
        }
    }

    pub(crate) fn coin_row_in_season(&self, id: i32) -> bool {
        self.npc_coin_shop.as_ref().is_none_or(|shop| shop.in_season(id))
    }

    /// Route one NPC-family packet, then raise the item events its inventory change earned, so a
    /// bought item counts for a "collect item" objective. This is the one raise: the buy paths
    /// themselves raise nothing, or a purchase would count twice.
    pub(super) fn handle_npc_packet(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        let before = self.inventory.state().clone();
        let Some(mut out) = self.route_npc_packet(inner, character, now_ms)? else {
            return Ok(None);
        };
        // T794: a 165/12 buy-back returns what a 165/5 sale took, at the sale price. It is no new
        // item, and counting it would let sell + buy-back loop a collect objective for free. The
        // wire predicate is owned by the Coin Store route (`is_coin_store_buy_back`: client request
        // writer `0x00c759c0`, sender `0x00c76600`, R). A sale needs no case:
        // ordinary collection progress counts gains only; held-item turn-ins recheck the bag.
        // T772: every NPC path that can add a pet adoption item (a coin or vendor buy, a
        // buy-back) settles it into the roster here, once, before the collect events: an adopted
        // item never sits in the bag, so it counts for nothing.
        self.settle_granted_pets(now_ms, &mut out)?;
        if !crate::npc_interaction::is_coin_store_buy_back(inner) {
            self.npc_inventory_events(&before, &mut out)?;
        }
        Ok(Some(out))
    }

    fn route_npc_packet(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        // Menu selection, coin buy/sell/buy-back and the legacy merchant buy.
        if matches!(inner, [26, 0, 10, 0, ..] | [165, 0, 4 | 5 | 12, 0, ..] | [66, 0, 43, 0, ..]) {
            self.expire_stale_merchant_menu();
        }
        // Membership can expire with a quest merchant's window still open.
        self.refresh_npc_quest_eligibility(current_unix_seconds());
        // A later choice, conversation answer or purchase must still reach the actor
        // the menu came from, not a regional reference point or another bound spawn.
        if matches!(inner, [26, 0, 6 | 10, 0, ..] | [165, 0, 4 | 5 | 12, 0, ..] | [66, 0, 43, 0, ..])
            && let Some(menu) = &mut self.npc_interaction
        {
            menu.refresh_actor(self.npc_visibility.as_ref());
        }
        // B2: every shop path below counts `per_player` limits for this character.
        if let Some(shop) = self.npc_coin_shop.as_mut() {
            shop.set_buyer(character.guid);
            if matches!(inner, [165, 0, 4 | 8, 0, ..] | [66, 0, 43, 0, ..]) {
                shop.refresh_quest_stock(self.npc_quests.as_ref());
            }
        }
        if inner.starts_with(&[26, 0, 8, 0]) && self.mitch.is_some() {
            self.close_mitch_prompt();
        }
        // Overworld enemies answer interact/select with the encounter's Attack
        // menu; Legacy also lists their GUIDs as ordinary NPCs (run 002115).
        if (inner.starts_with(&[26, 0, 8, 0]) || inner.starts_with(&[26, 0, 10, 0]))
            && let Some(actor) = crate::le::u64(inner, 4)
            && let Some(encounter) = self.encounter.as_ref()
            && encounter.is_field_actor(actor)
            // A quest giver can also start a lesson at one particular journal step.
            && encounter.entrance(actor).is_none_or(|(battle, _)| !self.quest_battle_locked(battle))
        {
            // An old or guessed 26/8 must not open another quest's card.
            if inner.starts_with(&[26, 0, 8, 0])
                && let Some((battle, _)) = self.encounter.as_ref().and_then(|e| e.entrance(actor))
                && let Some(line) = self.battle_closed(battle)
            {
                let mut out = Outcome::default();
                out.replies.push(chat::system(&line));
                return Ok(Some(out));
            }
            // T543: another actor's menu ends the open NPC conversation.
            self.quest_conversation = None;
            return Ok(None);
        }
        // The gateway answers the mail rows; gameplay owns sorting and the job referral.
        if let Some(out) = self.mailbox_choice_26_6(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_dialogue_26_6(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_dialogue_close_26_4(inner)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_client_objective_45_7(inner)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_journal_49_15(inner)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_quest_reply_49_2(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_quest_end_49_14(inner, character.guid)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_quest_abandon_26_23(inner)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.pet_treasure_26_8(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.station_interaction_26_8(inner, character)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.area_door_26_8(inner, character)? {
            return Ok(Some(out));
        }
        // A warpstone has no content key: every stone opens the Atlas here (`travel.rs`).
        if let Some(out) = self.warpstone_click_26_8(inner, character)? {
            return Ok(Some(out));
        }
        // P-banking: banker and vault clicks, 26/44, 42/17 and the Coin Shop's bank upgrades.
        if let Some(out) = self.bank_packet(inner, character)? {
            return Ok(Some(out));
        }
        // An extra spawn with no content record: a Station Cash display opens its shop (F3), a
        // `npc_presentation.json` row with a `click` answers it (F4); anything else falls through.
        if let Some(out) = self.sc_display_26_8(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.dressing_click_26_8(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.one_shot_click(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_interact_26_8(inner, character)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_select_26_10(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_store_165(inner, character)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_merchant_66(inner, character, now_ms)? {
            return Ok(Some(out));
        }
        if let Some(out) = self.npc_merchant_buy_66_43(inner, character)? {
            return Ok(Some(out));
        }
        Ok(None)
    }

    pub(super) fn encounter_dialogue(&mut self, speaker: u64, text: u32) -> io::Result<Vec<u8>> {
        // Fight actors have no town NPC key. Claim this click back from the event router
        // so Exit receives EndDialog and releases the close-up camera.
        if let Some(menu) = &mut self.npc_interaction {
            menu.close_dialogue();
            menu.set_foreign_click(false);
        }
        self.pending_quest_choice = None;
        self.pending_choice_packets.clear();
        self.quest_conversation = None;
        let exit = npc_interaction::dialogue_choice_row(npc_interaction::GOODBYE_CHOICE_RESPONSE, 4826);
        let mut packet = dialogue_packet_rows(text, vec![exit])
            .map_err(|_| invalid("encounter dialogue could not be encoded"))?;
        patch_npc_actor(&mut packet, speaker);
        Ok(packet)
    }

    fn npc_dialogue_26_6(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[26, 0, 6, 0]) {
            let selected = npc_interaction::decode_dialogue_response_26_6(inner)
                .map_err(|_| invalid("invalid dialogue response"))?;
            npc_event(serde_json::json!({"event": "dialogue_choice", "value": selected}));
            // T543: an open conversation answers its own 26/3 rows (ids 1..=5) before
            // any explainer or quest-offer handling; those rows never use 300/301/0.
            if let Some(open) = self.quest_conversation.take() {
                return Ok(Some(
                    self.npc_conversation_answer(open, selected, character)?,
                ));
            }
            if let Some(out) = self.answer_mitch(selected, character, now_ms)? {
                return Ok(Some(out));
            }
            // T773: a greeter tips row answers with the same dialogue rows and that
            // page's body. T844: the client only rebuilds the dialog window when
            // `isDialogShown` is false (`dialog.lua` `Show`), so the same 26/4 the
            // Goodbye row sends closes it first (`00aa0870` hides it) and the page 26/3
            // then runs `Show` again. It is read-only, so the interaction (and its
            // offered rows) stays open for another page or Goodbye. `record_dialogue`
            // stored the exact rows and the runtime actor, so the replay keeps a quest
            // row and the camera target on the NPC the player clicked.
            if let Some(page) = self
                .npc_interaction
                .as_mut()
                .and_then(|interaction| interaction.explainer_page(selected))
            {
                let mut dialogue = dialogue_packet_rows(page.body_string_id, page.rows)
                    .map_err(|_| invalid("NPC dialogue could not be encoded"))?;
                patch_npc_actor(&mut dialogue, page.runtime_guid);
                npc_event(serde_json::json!({
                    "event": "greeter_tips",
                    "content_key": page.content_key,
                    "response_id": selected
                }));
                return Ok(Some(Outcome {
                    replies: vec![END_DIALOG_26_4.to_vec(), dialogue],
                    ..Outcome::default()
                }));
            }
            // (R) The choice reply carries the row's response id (or its index);
            // the quest row is first, so accept either form.
            let harvest = matches!(selected, HARVEST_RESPONSE | 1)
                && self.pending_choice_packets.is_empty()
                && self.pending_quest_choice.is_some_and(|(actor, _, id)| {
                    id == COOK_GUMBO && self.npc_interaction.as_ref().is_some_and(|menu| {
                        menu.dialogue_has_row(actor, npc_interaction::dialogue_choice_row(HARVEST_RESPONSE, 389680))
                    })
                });
            if selected == npc_interaction::QUEST_CHOICE_RESPONSE || selected == 0 || harvest {
                if let Some((runtime_guid, key, quest_id)) = self.pending_quest_choice.take() {
                    let quest_id = if harvest { HARVEST_GUMBO } else { quest_id };
                    let mut held = std::mem::take(&mut self.pending_choice_packets);
                    if !held.is_empty() {
                        // 49/13 names the turn-in speaker by runtime actor GUID. The quest
                        // Talk named the content NPC key, which differs for an extra-spawn
                        // actor bound through a content_key, so patch the speaker here where
                        // the clicked runtime GUID is still known.
                        for packet in &mut held {
                            patch_npc_actor(packet, runtime_guid);
                        }
                        npc_event(
                            serde_json::json!({"event": "quest_end_from_choice", "quest_id": quest_id}),
                        );
                        return Ok(Some(Outcome {
                            replies: held,
                            ..Outcome::default()
                        }));
                    }
                    let mut out = Outcome::default();
                    if let Some(engine) = self.npc_quests.as_mut() {
                        let result = engine.offer(quest_id, key);
                        self.append_npc_quest_outcome(result, &mut out)?;
                    }
                    for packet in &mut out.replies {
                        patch_npc_actor(packet, runtime_guid);
                    }
                    npc_event(
                        serde_json::json!({"event": "quest_offer_from_choice", "quest_id": quest_id}),
                    );
                    return Ok(Some(out));
                }
            }
            // T538: after a click on an actor this router does not own (a world-event actor such
            // as the Voting Box), the 26/6 belongs to the bin's event route: a close here would
            // hide the client's prompt before the vote is read. Opening a new menu clears it.
            if self
                .npc_interaction
                .as_ref()
                .is_some_and(npc_interaction::NpcInteraction::foreign_click)
            {
                return Ok(None);
            }
            // A row this dialog did not send is answered with the ordinary close. That
            // is session-only: `pending_quest_choice` is this session's dialog state and
            // the saved character is untouched, which the T773 suite asserts.
            self.pending_quest_choice = None;
            self.pending_choice_packets.clear();
            if let Some(interaction) = &mut self.npc_interaction {
                interaction.close_dialogue();
            }
            return Ok(Some(Outcome {
                replies: vec![npc_interaction::encode_dialogue_close_26_4()],
                ..Outcome::default()
            }));
        }
        Ok(None)
    }

    /// T543: answer the open conversation's 26/3. `Next` shows the next line;
    /// `Finished` closes it and credits a `complete_after_dialogue` step through the
    /// quest engine; `Abandoned` (an answer the question does not offer) closes it
    /// and changes no quest or saved state. An answer from a player who is no longer
    /// in reach of the NPC (F810: the start gate checked range once) ends it the same
    /// way, before the answer is read. The cursor was already taken out of `self`, so
    /// every arm leaves the dialog closed unless it puts it back.
    fn npc_conversation_answer(
        &mut self,
        mut open: crate::quest_dialogue::OpenConversation,
        selected: i32,
        character: &CharacterState,
    ) -> io::Result<Outcome> {
        let in_reach = self.npc_interaction.as_ref().is_some_and(|interaction| {
            interaction.in_reach_of_active(open.npc_id, character.zone_id, character.position)
        });
        if !in_reach {
            npc_event(serde_json::json!({
                "event": "conversation_end",
                "quest_id": open.quest_id,
                "objective_id": open.objective_id,
                "outcome": "out_of_reach"
            }));
            return Ok(Outcome {
                replies: vec![END_DIALOG_26_4.to_vec()],
                ..Outcome::default()
            });
        }
        let mut out = Outcome::default();
        match open.conversation.answer(selected) {
            crate::quest_dialogue::ConversationStep::Next => {
                let line = open
                    .conversation
                    .line()
                    .ok_or_else(|| invalid("a continued conversation has no line"))?;
                let mut packet = conversation_packet(line)
                    .map_err(|_| invalid("NPC conversation could not be encoded"))?;
                patch_npc_actor(&mut packet, open.actor_id);
                npc_event(serde_json::json!({
                    "event": "conversation_line",
                    "quest_id": open.quest_id,
                    "objective_id": open.objective_id,
                    "text_id": line.text_id
                }));
                out.replies.push(packet);
                self.quest_conversation = Some(open);
            }
            crate::quest_dialogue::ConversationStep::Finished => {
                npc_event(serde_json::json!({
                    "event": "conversation_end",
                    "quest_id": open.quest_id,
                    "objective_id": open.objective_id,
                    "outcome": "finished"
                }));
                if open.complete_after_dialogue {
                    self.npc_quest_event(
                        crate::quest_engine::QuestEvent::DialogueFinished {
                            quest_id: open.quest_id,
                            objective_id: open.objective_id,
                            npc_id: open.npc_id,
                        },
                        &mut out,
                    )?;
                }
                // A finish that readies the quest opens its 49/13 end screen. Like the
                // held Talk path (released by 26/6 over the open dialog), it names the
                // runtime actor the client clicked, not the content key, and no 26/4
                // closes the dialog first.
                let mut end_screen = false;
                for packet in &mut out.replies {
                    if packet.starts_with(&[49, 0, 13, 0]) {
                        patch_npc_actor(packet, open.actor_id);
                        end_screen = true;
                    }
                }
                if !end_screen {
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
            }
            crate::quest_dialogue::ConversationStep::Abandoned => {
                out.replies.push(END_DIALOG_26_4.to_vec());
                npc_event(serde_json::json!({
                    "event": "conversation_end",
                    "quest_id": open.quest_id,
                    "objective_id": open.objective_id,
                    "outcome": "abandoned"
                }));
            }
        }
        Ok(out)
    }

    fn npc_dialogue_close_26_4(&mut self, inner: &[u8]) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[26, 0, 4, 0]) {
            if inner.len() != 4 {
                return Err(invalid("invalid dialogue close request"));
            }
            // T844: a page replay closes the dialog first and the client echoes that
            // close (`00aa0870` -> `009f6890` sends its own 26/4 while hiding), so the
            // first close after a page is the echo, not the player leaving: swallow it
            // and keep the recorded page rows answerable.
            let echoed = self
                .npc_interaction
                .as_mut()
                .is_some_and(|interaction| interaction.take_dialog_close_echo());
            if echoed {
                return Ok(Some(Outcome::default()));
            }
            // T543: the player closed the dialog; a complete_after_dialogue step stays
            // open and its next Talk starts the conversation again at the first line.
            self.quest_conversation = None;
            // (R) Also accept an inbound empty 26/4 if the client mirrors EndDialog.
            if let Some(interaction) = &mut self.npc_interaction {
                interaction.close_dialogue();
            }
            return Ok(Some(Outcome::default()));
        }
        Ok(None)
    }

    /// 45/7: the client says a goal it judges itself is met (W175). Only an open goal of
    /// the character's own active quest can move; anything else changes nothing (R).
    fn npc_client_objective_45_7(&mut self, inner: &[u8]) -> io::Result<Option<Outcome>> {
        if let Some(client_id) = crate::quest_engine::decode_client_complete(inner)
            .map_err(|_| invalid("invalid client objective completion"))?
        {
            let mut out = Outcome::default();
            self.npc_quest_event(
                crate::quest_engine::QuestEvent::ClientReported { client_id },
                &mut out,
            )?;
            npc_event(serde_json::json!({
                "event": "client_objective",
                "outcome": if out.changed { "advanced" } else { "ignored" }
            }));
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn npc_journal_49_15(&mut self, inner: &[u8]) -> io::Result<Option<Outcome>> {
        if let Some(request) = crate::quest_journal::decode(inner)
            .map_err(|_| invalid("invalid quest journal request"))?
        {
            // 49/15 names an ORIGINAL quest id; an id the crosswalk does not list gets one
            // chat line and changes nothing (R).
            let Some(request) =
                crate::quest_journal::translate(request, &self.breadcrumb_crosswalk)
            else {
                npc_event(serde_json::json!({"event": "quest_journal", "outcome": "unlisted"}));
                return Ok(Some(Outcome {
                    replies: vec![chat::system(crate::quest_journal::BREADCRUMB_REFUSED)],
                    ..Outcome::default()
                }));
            };
            let Some(engine) = self.npc_quests.as_mut() else {
                return Ok(Some(Outcome::default()));
            };
            let breadcrumb = matches!(
                request,
                crate::quest_journal::JournalRequest::Breadcrumb { .. }
            );
            let result = crate::quest_journal::handle(engine, request, &self.breadcrumb_quests);
            let refused = breadcrumb && result.denial.is_some() && result.outbound.is_empty();
            // A chapter page of the Hero's Journal selects the quest it shows, held or not, and
            // the client's panel and map then follow an id it has no quest for. A refused
            // selection hands the tracked quest back. Only the field is set: the panel reads it
            // when the journal closes, and the page being read stays as it is
            // (`QuestHelper.lua` `setHelperCurrentQuest`, `HUD.lua` `showMain`).
            let tracked = (matches!(request, crate::quest_journal::JournalRequest::Select { .. })
                && result.denial.is_some())
                .then(|| engine.state().selected_quest_id)
                .flatten();
            npc_event(serde_json::json!({
                "event": "quest_journal",
                "request": format!("{request:?}"),
                "outcome": if result.changed {
                    "changed"
                } else if result.denial.is_some() {
                    "rejected"
                } else {
                    "unchanged"
                }
            }));
            let mut out = Outcome::default();
            self.append_npc_quest_outcome(result, &mut out)?;
            if let Some(id) = tracked.and_then(|id| i32::try_from(id).ok()) {
                out.replies.push(crate::base_ui::execute_script(
                    "QuestHelper.setHelperCurrentQuest",
                    &[id],
                )?);
            }
            if refused {
                out.replies
                    .push(chat::system(crate::quest_journal::BREADCRUMB_REFUSED));
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn npc_quest_reply_49_2(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[49, 0, 2, 0]) {
            let (quest_id, accept) = npc_interaction::decode_quest_reply_49_2(inner)
                .map_err(|_| invalid("invalid quest accept/decline reply"))?;
            let accept = accept && self.present_quest_available(quest_id);
            use super::live_events::TruffleBatch;
            let batch = self.prepare_truffle_batch(quest_id, accept)?;
            let accept = accept && !matches!(batch, TruffleBatch::Full);
            let Some(engine) = self.npc_quests.as_mut() else {
                npc_event(serde_json::json!({
                    "event": "quest_reply",
                    "quest_id": quest_id,
                    "accepted": accept,
                    "outcome": "unavailable"
                }));
                return Ok(Some(Outcome::default()));
            };
            let mut out = Outcome::default();
            let result = if accept {
                engine.accept_with(quest_id, |grant| {
                    super::crafting::give_quest_supplies(
                        grant, &mut self.inventory, &mut self.learned_recipes,
                        &self.recipe_catalog, &mut out,
                    ).inspect_err(|error| {
                        out.replies.push(chat::system(&format!(
                            "Quest supplies not delivered: {error}. Talk to the giver to try again."
                        )));
                    })
                })
            } else {
                engine.decline(quest_id)
            };
            // T418: an accept of a closed live event withdraws the offer
            // (changed, with a denial); it is not an accept.
            let accepted = accept && result.changed && result.denial.is_none();
            npc_event(serde_json::json!({
                "event": "quest_reply",
                "quest_id": quest_id,
                "accepted": accept,
                "outcome": if !result.changed {
                    "rejected"
                } else if result.denial.is_some() {
                    "withdrawn"
                } else if accept {
                    "accepted"
                } else {
                    "declined"
                }
            }));
            self.append_npc_quest_outcome(result, &mut out)?;
            match batch {
                TruffleBatch::Ready(inventory, packets, now) if accepted => {
                    self.inventory = inventory;
                    self.truffle_batch_ms = Some(now);
                    out.replies.extend(packets);
                }
                TruffleBatch::Full => out.replies.push(chat::system("Make room for the truffles and talk to Fenwink again.")),
                _ => {}
            }
            // T361: an accept can complete a job-level goal the character already
            // meets. A refused or withdrawn accept starts no quest.
            if accepted {
                self.start_present_quest(quest_id, &mut out);
                if quest_id == 3_954_720 {
                    // Coal can be earned in the public event before visiting Everett.
                    let quantity = self.material_count(70454).min(50) as u32;
                    if quantity > 0 {
                        self.npc_quest_event(
                            crate::quest_engine::QuestEvent::CollectItem { item_id: 70454, quantity },
                            &mut out,
                        )?;
                    }
                }
                self.switch_to_quest_job(quest_id, character.guid, &mut out)?;
                self.credit_job_level_goals(&mut out)?;
                self.teach_quest_recipes(&mut out)?;
                if quest_id == mitch::QUEST {
                    self.disguise_at_mitch(character, now_ms, &mut out)?;
                }
            }
            // End the NPC dialog so the client leaves dialog camera and restores
            // the HUD (native run 200411 stayed in dialog view after accepting).
            out.replies.push(END_DIALOG_26_4.to_vec());
            // Accept hides the quest window but leaves the HUD down until this; a decline
            // restores it itself.
            if accepted && self.direct_quests {
                out.replies.push(DISMISS_QUEST_26_29.to_vec());
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn npc_quest_end_49_14(&mut self, inner: &[u8], player_guid: u64) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[49, 0, 14, 0]) {
            let quest_id = npc_interaction::decode_quest_end_reply_49_14(inner)
                .map_err(|_| invalid("invalid quest end reply"))?;
            let Some(engine) = &self.npc_quests else {
                return Ok(Some(Outcome::default()));
            };
            let profile_state = self
                .profiles
                .as_ref()
                .map(|profiles| profiles.state().clone())
                .unwrap_or_else(|| ProfileState {
                    version: 1,
                    active: 1,
                    unlocked: BTreeSet::from([1]),
                    experience: Default::default(),
                });
            // (R) Preserve pre-existing stack counts even if the reconstructed 100-slot
            // limit is lower; any new slot still has to fit within that existing floor.
            let bag_capacity = self.inventory.state().bag_capacity();
            let mut reward_state =
                RewardState::new(self.inventory.clone(), profile_state.clone(), bag_capacity)
                    .with_boost(self.payout_boost())
                    .with_curves(self.reward_curves())
                    .with_gender(self.gender);
            let mut staged_engine = engine.clone();
            let Ok(bow) = self.present_turnin(quest_id) else {
                return Ok(Some(Outcome::default()));
            };
            let mut out = Outcome::default();
            if crate::quest_engine::inventory_turnin(quest_id)
                && engine.state().pending_turnin == Some(quest_id)
            {
                engine.consume_inventory_turnin(quest_id, &mut reward_state.inventory, &mut out.replies)?;
            }
            let (quest, next_state) = staged_engine.finish_turnin_with_bonus(quest_id, &reward_state, bow)?;
            let next_profiles = if self.profiles.is_some() {
                if next_state.profiles == profile_state {
                    None
                } else {
                    let directory = self
                        .profile_content_directory
                        .as_deref()
                        .ok_or_else(|| invalid("quest XP needs profile content"))?;
                    Some(Profiles::adopt(
                        &self.profiles,
                        directory,
                        next_state.profiles.clone(),
                    )?)
                }
            } else if next_state.profiles != profile_state {
                return Err(invalid("quest XP needs character profile state"));
            } else {
                None
            };

            self.npc_quests = Some(staged_engine);
            let completed = quest.denial.is_none() && quest.changed;
            if completed {
                self.inventory = next_state.inventory;
            } else {
                // A denied reward must leave the hand-in items and the original bag intact.
                out.replies.clear();
            }
            let level = self.active_job_level();
            if let Some(profiles) = next_profiles {
                self.profiles = Some(profiles);
            }
            self.refresh_npc_quest_eligibility(current_unix_seconds());
            // The accepted turn-in is the one-shot completion record. A replayed 49/14 is denied
            // (no pending turn-in), and the job-gate release sets `changed` with a denial.
            self.append_npc_quest_outcome(quest, &mut out)?;
            self.settle_new_job_level(level, &mut out)?;
            // T361: a quest's own job XP can raise the level that another active
            // job-level goal watches, so the turn-in notifies like every level path.
            self.sync_job_level_objectives(&mut out)?;
            if completed {
                // T229: the quest's Station Cash kind is one more reward on the staged clone.
                self.pay_earned_station_cash(
                    crate::station_cash::EarnSource::Quest { id: quest_id },
                    &mut out,
                )?;
                self.finish_present_quest(quest_id, &mut out);
                if quest_id == mitch::QUEST {
                    self.end_mitch(&mut out);
                }
                // A Mystery Gift the reward paid opens at once (`mystery_chests.json` gifts).
                self.open_gifts(player_guid, &mut out);
                // L1241: a recipe the reward teaches (`RewardGrant::recipe_ids`).
                self.teach_quest_recipes(&mut out)?;
            }
            out.replies.push(END_DIALOG_26_4.to_vec());
            // The line goes straight on (`-zp-94_-ImE` 223-224); with nothing more to offer,
            // the HUD comes back.
            if !self.direct_quests {
                return Ok(Some(out));
            }
            let active = self.active_profile();
            let next = self.npc_quests.as_ref().and_then(|engine| {
                let giver = engine.turnin_npc_id(quest_id)?;
                let interaction = self.npc_interaction.as_ref()?;
                Some((
                    giver,
                    interaction.offerable_quest_for_talk_as(giver, engine, active)?,
                ))
            });
            if let Some((giver, next)) = next.filter(|_| completed) {
                if let Some(engine) = self.npc_quests.as_mut() {
                    let result = engine.offer(next, giver);
                    self.append_npc_quest_outcome(result, &mut out)?;
                }
                let actor = self
                    .last_npc_dialogue
                    .as_ref()
                    .filter(|last| last.2 == giver)
                    .map_or(giver, |last| last.1);
                for packet in &mut out.replies {
                    if packet.starts_with(&[49, 0, 1, 0]) {
                        patch_npc_actor(packet, actor);
                    }
                }
            } else {
                out.replies.push(DISMISS_QUEST_26_29.to_vec());
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    /// Client body is 8 bytes: writer `0x00c0a350` runs the preamble `0x0090ac70` (u16 family
    /// 26, u16 subtype 23) and then appends the u32 quest id from `this+0x10` (ctor `0x00c09f60`).
    fn npc_quest_abandon_26_23(&mut self, inner: &[u8]) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[26, 0, 23, 0]) {
            let (8, Some(quest_id)) = (inner.len(), crate::le::u32(inner, 4)) else {
                return Err(invalid("invalid quest abandon request"));
            };
            let mut out = Outcome::default();
            let result = self
                .npc_quests
                .as_mut()
                .map(|engine| engine.abandon(quest_id));
            let abandoned = result.as_ref().is_some_and(|result| result.changed);
            if let Some(result) = result {
                self.append_npc_quest_outcome(result, &mut out)?;
            }
            if abandoned && quest_id == mitch::QUEST {
                self.end_mitch(&mut out);
            }
            // T543: an abandoned quest cannot be completed by a conversation it had
            // open; clear only on a real abandon, so a refused 26/23 changes nothing.
            if abandoned
                && self
                    .quest_conversation
                    .as_ref()
                    .is_some_and(|open| open.quest_id == quest_id)
            {
                self.quest_conversation = None;
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    /// T557: a click on a placed cake. A busy player does not click it; like every refused cake
    /// click it is silent (R).
    fn cake_click(&self, guid: u64) -> Outcome {
        Outcome {
            shared_cake: (!self.activity_busy())
                .then_some(crate::placed_cakes::Action::Click { guid }),
            ..Outcome::default()
        }
    }

    fn npc_interact_26_8(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
    ) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[26, 0, 8, 0]) {
            let request = npc_interaction::decode_npc_interact_26_8(inner)
                .map_err(|_| invalid("invalid NPC interaction request"))?;
            // The Halloween draw also includes ambient NPCs with no permanent talk menu.
            if let Some(treat) = self.treat_interaction(character, request.target)? {
                return Ok(Some(treat));
            }
            let Some((key, at)) = self.content_npc_actor(request.target) else {
                // T557: a placed cake is the shared registry's to answer, after the commit.
                if crate::placed_cakes::is_cake(request.target) {
                    return Ok(Some(self.cake_click(request.target)));
                }
                // T538: a click on an actor this router does not own (a player menu or a
                // world-event actor such as the Voting Box) marks the next 26/6 as that
                // route's; the open menu itself stays, as the T773 suite pins.
                if let Some(interaction) = &mut self.npc_interaction {
                    interaction.set_foreign_click(true);
                }
                npc_event(serde_json::json!({
                    "event": "npc_interact",
                    "guid": request.target,
                    "content_key": serde_json::Value::Null,
                    "outcome": "none",
                    "reason": "unknown_runtime_guid"
                }));
                return Ok(None);
            };
            if let Some(refusal) = self.busy_interaction_refusal() {
                npc_event(serde_json::json!({
                    "event": "npc_interact",
                    "guid": request.target,
                    "content_key": key,
                    "outcome": "refused",
                    "reason": "busy"
                }));
                return Ok(Some(refusal));
            }
            npc_event(serde_json::json!({
                "event": "npc_interact",
                "guid": request.target,
                "content_key": key
            }));
            let Some(interaction) = &mut self.npc_interaction else {
                npc_event(serde_json::json!({
                    "event": "npc_menu",
                    "guid": request.target,
                    "content_key": key,
                    "options": [],
                    "outcome": "none",
                    "reason": "npc_content_unavailable"
                }));
                return Ok(None);
            };
            // T836: a refused click (unknown NPC, out of range) answers nothing and keeps the
            // session; it used to end it (native 2026-10-27, Samantha).
            let menu = match interaction.interact_at(
                key,
                Some((request.target, at)),
                character.zone_id,
                character.position,
                self.npc_quests.as_ref(),
                self.npc_coin_shop.as_ref(),
            ) {
                Ok(menu) => menu,
                Err(error) => {
                    npc_event(serde_json::json!({
                        "event": "npc_menu", "guid": request.target, "content_key": key,
                        "options": [], "outcome": "refused", "reason": refusal_reason(&error)
                    }));
                    return Ok(None);
                }
            };
            // The normal talk must still work before the duel. A different job
            // at the challenge step gets Sampson's gear request (Global.Text 383008).
            if key == 9_500_000_767 && self.active_profile() != Some(43)
                && self.npc_quests.as_ref().is_some_and(|journal| {
                    journal.current_objectives(3_030_038).iter().any(|goal| goal.id == 2)
                })
            {
                return Ok(Some(Outcome {
                    replies: vec![chat::system("Put on your brawler gear, and then we will fight!")],
                    ..Outcome::default()
                }));
            }
            if menu.options.is_empty() {
                return Ok(Some(Outcome::default()));
            }
            // T543: an accepted interaction ends the open conversation. A busy or
            // failed interaction returned above, so it changes nothing.
            self.quest_conversation = None;
            let options: Vec<_> = menu
                .options
                .iter()
                .map(|option| {
                    let action = match option.action {
                        npc_interaction::NpcAction::Talk => "talk",
                        npc_interaction::NpcAction::TurnInQuest { .. } => "turn_in_quest",
                        npc_interaction::NpcAction::Shop => "shop",
                        npc_interaction::NpcAction::Race => "race",
                        npc_interaction::NpcAction::Derby => "derby",
                        npc_interaction::NpcAction::Garage => "garage",
                        npc_interaction::NpcAction::Soccer { .. } => "soccer",
                        npc_interaction::NpcAction::CardDuel { .. } => "card_duel",
                        npc_interaction::NpcAction::BuyCardPack { .. } => "card_pack",
                        npc_interaction::NpcAction::DigSite { .. } => "dig_site",
                        npc_interaction::NpcAction::TowerDefense { .. } => "tower_defense",
                        npc_interaction::NpcAction::Pirates { .. } => "pirates",
                        npc_interaction::NpcAction::BoardGame { .. } => "board_game",
                        npc_interaction::NpcAction::Lobby { .. } => "lobby",
                        npc_interaction::NpcAction::Fish => "fish",
                        npc_interaction::NpcAction::Learn { .. } => "learn",
                        npc_interaction::NpcAction::Challenge { .. } => "challenge",
                    };
                    serde_json::json!({
                        "id": option.id,
                        "action": action,
                        "string_id": option.string_id
                    })
                })
                .collect();
            npc_event(serde_json::json!({
                "event": "npc_menu",
                "guid": request.target,
                "content_key": key,
                "options": options
            }));
            let mut packet = menu.packet;
            // (R) The client request target is treated as the runtime actor GUID; the content
            // service uses the stable regional NPC key internally.
            packet[4..12].copy_from_slice(&request.target.to_le_bytes());
            let mut out = Outcome::default();
            // An accepted menu interaction is distinct from the Talk action selected by 26/10.
            self.npc_quest_event(
                crate::quest_engine::QuestEvent::InteractNpc {
                    npc_id: request.target,
                },
                &mut out,
            )?;
            out.replies.push(packet);
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn npc_select_26_10(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[26, 0, 10, 0]) {
            let (16, Some(runtime_guid), Some(option_id)) = (
                inner.len(),
                crate::le::u64(inner, 4),
                crate::le::i32(inner, 12),
            ) else {
                return Err(invalid("invalid NPC menu selection"));
            };
            let Some(key) = self.content_npc_key(runtime_guid) else {
                npc_event(select_event_with_reason(
                    runtime_guid,
                    None,
                    option_id,
                    "none",
                    Some("unknown_runtime_guid"),
                ));
                return Ok(None);
            };
            if let Some(refusal) = self.busy_interaction_refusal() {
                npc_event(select_event_with_reason(
                    runtime_guid,
                    Some(key),
                    option_id,
                    "refused",
                    Some("busy"),
                ));
                return Ok(Some(refusal));
            }
            // Clone the menu for the select() call only: the tables are Arc-backed and the
            // owned active menu is small. Assigning it back ends the clone before any
            // service call, so nothing is held across gameplay work or a save. The gateway
            // only keeps this clone when the whole request succeeds, so a later failed child
            // cannot leave the shared menu consumed.
            let Some(mut interaction) = self.npc_interaction.clone() else {
                npc_event(select_event_with_reason(
                    runtime_guid,
                    Some(key),
                    option_id,
                    "none",
                    Some("npc_content_unavailable"),
                ));
                return Ok(None);
            };
            let mut selected = interaction.select(
                inner,
                character.zone_id,
                character.position,
                self.npc_quests.as_mut(),
            );
            // The last seasonal row can expire between the menu and the click. Reject
            // before committing the staged interaction, which already marked the shop open.
            if let Ok(NpcSelection::Shop(window)) = &selected
                && let Some(shop) = &self.npc_coin_shop
                && window.items.iter().all(|item| shop.sale_block(item.item_id).is_some())
            {
                selected = Err(npc_interaction::NpcInteractionError::InvalidOption);
            }
            // Refusals change nothing: a selection the service rejected must not commit the
            // staged clone (it can carry menu/shop mutations made before the error).
            if selected.is_ok() {
                // T543: an accepted menu action ends the open conversation; `talk_to_npc`
                // starts the new step's conversation when it has one.
                self.quest_conversation = None;
                self.npc_interaction = Some(interaction);
            }
            let mut out = Outcome::default();
            let mut consume_menu = false;
            match selected {
                Ok(NpcSelection::Talk(context)) => {
                    if key == mitch::MITCH {
                        self.tick_mitch(character, now_ms, &mut out)?;
                    }
                    self.talk_to_npc(
                        runtime_guid,
                        key,
                        option_id,
                        context,
                        character,
                        &mut out,
                    )?;
                    // A direct offer replaces this menu. A second 26/10 from
                    // it must not print another offer; a new 26/8 can reopen it.
                    consume_menu = out.replies.iter().any(|p| p.starts_with(&[49, 0, 1, 0]));
                }
                Ok(NpcSelection::Shop(window)) => {
                    // The coin vendor's stock is 165/10, not the 66/42 Station Cash list: 66/42
                    // opens the client's Station Cash window and its rows are store bundle ids.
                    // 165/10 raises HandlerMerchant:Show("CoinStore") with the coin window and
                    // fills its stock rows. The row carries the display fields from the item
                    // definition; the displayed price is the definition's coin purchase price,
                    // so a stale definition is updated from stores.json first.
                    let (packets, stock) = coin_merchant_packets(&window, self, now_ms)
                        .map_err(|_| invalid("NPC merchant list could not be encoded"))?;
                    out.replies.extend(packets);
                    npc_event(select_event(runtime_guid, Some(key), option_id, "shop"));
                    npc_event(shop_open_event(runtime_guid, key, stock.len()));
                    // F3: the window's 165/8 asks for these to be buyable (`dynamic_list_update`).
                    if let Some(shop) = self.npc_coin_shop.as_mut() {
                        shop.open_merchant(stock, npc_interaction::NpcInteraction::is_traveller(key));
                    }
                }
                Ok(NpcSelection::Race) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "race"));
                    // (R) Ordinary entry: the NPC service proved range and that this exact
                    // option was offered; the kart service decides admission. Staged, so a
                    // failure after the job switch leaves the player exactly as they were.
                    let busy = self.activity_busy();
                    match self.kart_entry.as_ref().map(|kart| kart.admit(key, busy)) {
                        Some(Ok(())) => {
                            // P-kart-racing: the gate's own speedway row, so a Snowhill gate
                            // never starts the Wildwood race.
                            let row = self.kart_entry.as_ref().and_then(|k| k.gate_row(key));
                            out = self.commit_if_changed(|staged| {
                                staged.begin_kart_row(character, row)
                            })?;
                        }
                        Some(Err(denied)) => out.replies.push(chat::system(denied.message())),
                        None => out.replies.push(chat::system(
                            crate::kart_gateway::EntryDenied::NoRace.message(),
                        )),
                    }
                }
                Ok(NpcSelection::Derby) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "derby"));
                    // (R) The NPC service proved range and that this exact option was offered;
                    // the derby service decides admission. Staging keeps the job switch atomic.
                    let busy = self.activity_busy();
                    match self.derby.as_ref().map(|derby| derby.admit(key, busy)) {
                        Some(Ok(())) => {
                            let row = self.derby_row_for(key);
                            out = self.commit_if_changed(|staged| {
                                staged.begin_derby(character, now_ms, row)
                            })?;
                            // The dialog camera closes before the native 39/16 offer.
                            out.replies.insert(0, END_DIALOG_26_4.to_vec());
                        }
                        Some(Err(denied)) => out.replies.push(chat::system(denied.message())),
                        None => out.replies.push(chat::system(
                            crate::derby_gateway::DerbyEntryDenied::Unavailable.message(),
                        )),
                    }
                }
                Ok(NpcSelection::Garage) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "garage"));
                    // The mechanic's door is the Games row's offer, staged the same way; a
                    // player with no car gets its refusal and nothing changes.
                    out = self.commit_if_changed(|staged| {
                        let mut out = Outcome::default();
                        staged.begin_garage(character, &mut out)?;
                        Ok(out)
                    })?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Soccer(game)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "soccer"));
                    // L932: staged, so a refusal leaves the player exactly as they were.
                    out = self.commit_if_changed(|staged| staged.begin_soccer_gate(game, character))?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::CardDuel(activity)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "card_duel"));
                    // Session-only, so `changed` stays false: staged, the run would be thrown away.
                    out = self.begin_npc_card_duel(activity)?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::BuyCardPack { item_id, coins }) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "card_pack"));
                    out = self.commit_if_changed(|staged| staged.buy_card_pack(item_id, coins))?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::DigSite(game)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "dig_site"));
                    out = self.commit_if_changed(|staged| staged.begin_dig_site(game, character.guid, now_ms))?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Pirates(arena)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "pirates"));
                    // Staged, as for the Games window's row; a refusal answers with its line.
                    out = self.commit_if_changed(|staged| {
                        let mut out = Outcome::default();
                        let text = match usize::try_from(arena).unwrap_or(0) {
                            0 => staged.join_pirates(character, &mut out)?,
                            arena => staged.begin_pirates(arena, character, &mut out)?,
                        };
                        if !out.changed {
                            out.replies.push(chat::system(&text));
                        }
                        Ok(out)
                    })?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::BoardGame(game)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "board_game"));
                    out = self.begin_board_game(game, character.guid)?;
                    self.music_stand_picked(key, &mut out)?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Lobby(lobby_type)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "lobby"));
                    out.open_lobby = Some(lobby_type);
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::TowerDefense(game)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "tower_defense"));
                    // Range and the exact option are proved, and a busy player was refused above.
                    out = self.begin_tower_defense(game)?;
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Learn(trainer)) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "learn"));
                    // (R) Ordinary unlock: the NPC service proved range and that this exact
                    // option was offered; `learn_job` decides the rest.
                    out = self.commit_if_changed(|staged| staged.learn_job(&trainer))?;
                    for packet in &mut out.replies {
                        if packet.starts_with(&[49, 0, 13, 0]) {
                            patch_npc_actor(packet, runtime_guid);
                        }
                    }
                    // Leave the NPC dialog camera first (see the fishing choice).
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Fish) => {
                    consume_menu = true;
                    npc_event(select_event(runtime_guid, Some(key), option_id, "fish"));
                    // (R) Ordinary entry: the NPC service proved range and that this exact
                    // option was offered; the fishing service decides admission. Staged, so a
                    // refusal leaves the player exactly as they were.
                    out = self.commit_if_changed(|staged| staged.begin_fishing(key, character))?;
                    // Leave the NPC dialog camera first (it otherwise outlives a menu choice,
                    // as the quest accept showed in native run 200411).
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Challenge(id)) => {
                    consume_menu = true;
                    npc_event(select_event(
                        runtime_guid,
                        Some(key),
                        option_id,
                        "challenge",
                    ));
                    out = self.commit_if_changed(|staged| staged.begin_world_challenge(id, key, character.zone_id))?;
                    // The dialog camera closes before the 39/16 start screen.
                    out.replies.insert(0, END_DIALOG_26_4.to_vec());
                }
                Ok(NpcSelection::Quest(quest)) => {
                    let has_offer = quest.outbound.iter().any(|message| {
                        matches!(
                            message,
                            crate::quest_engine::OutboundMessage::Quest(
                                crate::quest_engine::QuestMessage::QuestInfo { .. }
                            )
                        )
                    });
                    self.append_npc_quest_outcome(quest, &mut out)?;
                    npc_event(select_event_with_reason(
                        runtime_guid,
                        Some(key),
                        option_id,
                        if has_offer { "offer" } else { "none" },
                        if has_offer {
                            None
                        } else {
                            Some("quest_turnin")
                        },
                    ));
                }
                Err(crate::npc_interaction::NpcInteractionError::NeedsQuestEngine) => {
                    out.replies
                        .push(chat::system("Quest data is unavailable in this area."));
                    npc_event(select_event_with_reason(
                        runtime_guid,
                        Some(key),
                        option_id,
                        "none",
                        Some("quest_engine_unavailable"),
                    ));
                }
                Err(error) => {
                    npc_event(select_event_with_reason(
                        runtime_guid,
                        Some(key),
                        option_id,
                        "none",
                        Some(refusal_reason(&error)),
                    ));
                    // T836: refused (stale or far): nothing happens and the session stays.
                    return Ok(None);
                }
            }
            if consume_menu && out.changed {
                if let Some(interaction) = &mut self.npc_interaction {
                    interaction.consume_active();
                }
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    /// (R) Check the same unlocked job for both class and minimum rank, even if another
    /// job is active. Content without progression follows the permissive equip route.
    fn vendor_rank_eligible(&self, item: i32) -> bool {
        let Some(profiles) = &self.profiles else {
            return true;
        };
        let Some((minimum, _)) = self.inventory.vendor_gear(item) else {
            return true;
        };
        minimum <= 0 || profiles.state().unlocked.iter().any(|&job| {
            self.inventory.vendor_class_allowed(item, job) && profiles.rank(job) >= minimum as u32
        })
    }

    /// 165/4 buy and 165/5 sell, plus the siblings (W172): 2 definitions, 8 list update,
    /// 12 buy-back, 14 gift (always refused).
    fn npc_store_165(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
    ) -> io::Result<Option<Outcome>> {
        if let &[0xa5, 0, subtype @ (2 | 4 | 5 | 8 | 12 | 14), 0, ..] = inner {
            let purchase = if subtype == 4 && inner.len() == 28 {
                crate::le::i32(inner, 16)
            } else {
                None
            };
            let refusal = purchase.and_then(|item| {
                // Merchant zero is the separate gamedock Coin Shop, not a job vendor.
                if crate::le::u64(inner, 4)? != 0 && !self.vendor_rank_eligible(item) {
                    return Some(crate::coin_shop::RESULT_FAILURE);
                }
                self.vehicle_buy_refusal(item, crate::le::u32(inner, 24)?)
            });
            // The Coin Shop window names no merchant and opens anywhere, at home too, but a fight,
            // a race or a minigame closes it. A vendor the player has open keeps its own checks.
            let window_busy = matches!((subtype, inner.len()), (4, 28) | (5, 20))
                && crate::le::u64(inner, 4) == Some(0)
                && self.busy_outside_housing();
            if let Some(shop) = &mut self.npc_coin_shop {
                let Some(interaction) = &mut self.npc_interaction else {
                    return Ok(None);
                };
                let Some(visibility) = &self.npc_visibility else {
                    return Ok(None);
                };
                // Only buys and sells name a merchant; 165/8 is 4 bytes and 165/2 and 165/12
                // carry other fields at 4..12, so those are never rewritten (W172).
                let merchant = crate::le::u64(inner, 4).unwrap_or(0);
                let mut request = inner.to_vec();
                if matches!(subtype, 4 | 5)
                    && let Some(key) = visibility.content_key(merchant)
                    && let Some(field) = request.get_mut(4..12)
                {
                    field.copy_from_slice(&key.to_le_bytes());
                }
                let content_key = crate::le::u64(&request, 4).unwrap_or(0);
                // The shop was built with the login-time inventory; without this
                // a purchase overwrote everything earned since (10-15 audit).
                shop.sync_inventory(self.inventory.clone());
                shop.sync_pet_room(self.pets.room());
                let window_busy = window_busy
                    && interaction
                        .check_coin_store(inner, character.zone_id, character.position)
                        .is_err();
                let outcome = if window_busy && subtype == 5 {
                    Ok(shop.refuse_sell(&request, crate::coin_shop::RESULT_FAILURE))
                } else if window_busy {
                    Ok(shop.refuse_coin_buy(&request, crate::coin_shop::RESULT_FAILURE)?)
                } else if let Some(code) = refusal {
                    Ok(shop.refuse_coin_buy(&request, code)?)
                } else {
                    interaction.handle_coin_store(shop, &request, character.zone_id, character.position)
                };
                match outcome {
                    Ok(outcome) => {
                        npc_event(serde_json::json!({
                            "event": "shop_txn",
                            "guid": merchant,
                            "content_key": content_key,
                            "subtype": subtype,
                            "outcome": if outcome.result_code == crate::coin_shop::RESULT_SUCCESS {
                                "accepted"
                            } else {
                                "refused"
                            },
                            "result": outcome.result_code
                        }));
                        self.inventory = shop.inventory().clone();
                        let mut out = Outcome {
                            replies: outcome.replies,
                            changed: outcome.changed,
                            granted_items: outcome.granted,
                            ..Outcome::default()
                        };
                        // The client's Sell page shows nothing for a refused sale.
                        if window_busy {
                            out.replies.push(chat::system(
                                "Finish what you are doing before you use the Coin Shop.",
                            ));
                        } else if subtype == 5
                            && outcome.result_code != crate::coin_shop::RESULT_SUCCESS
                        {
                            out.replies.push(chat::system(
                                "That was not sold. You may be wearing it, or it cannot be sold.",
                            ));
                        }
                        // F3: a kart bought in a mechanic's window is a loadout at once (66/43's
                        // rule), not only at the next garage visit.
                        if out.changed {
                            self.adopt_vehicles(&mut out, purchase);
                        }
                        return Ok(Some(out));
                    }
                    Err(error) => {
                        npc_event(serde_json::json!({
                            "event": "shop_txn",
                            "guid": merchant,
                            "content_key": content_key,
                            "subtype": subtype,
                            "outcome": "rejected",
                            "reason": format!("{error:?}")
                        }));
                        return Err(invalid("NPC Coin Store transaction was rejected"));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Marketplace siblings (W172): wallet, status, SKU and code lists, account info, and the
    /// Station Cash order rows. The shop answers; a paid order is one staged commit.
    fn npc_merchant_66(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if matches!(
            inner,
            [
                66,
                0,
                1 | 3 | 10 | 12 | 14 | 16 | 18 | 20 | 22 | 25 | 27 | 38,
                0,
                ..
            ]
        ) {
            if inner[2] == 3 {
                self.name_window = false;
            }
            // T230: the shared busy table gates a Station Cash order exactly like an activity.
            // A player at home is decorating, not busy: the shop sells there too.
            // P-games-window: an open offer's own advertised bundles may be bought before Go.
            let at_offer = self.buys_at_offer(inner);
            let busy = self.busy_outside_housing() && !at_offer;
            let Some(shop) = &mut self.npc_coin_shop else {
                return Ok(None);
            };
            // The shop was built with the login-time inventory and a changed outcome adopts its
            // copy, so every message starts from the live bag: an order's staged grant, the first
            // wallet read's welcome grant (66/10, which once undid every coin and item since
            // login), a preview's ownership check and the 66/38 owned flags (T484).
            shop.sync_inventory(self.inventory.clone());
            shop.sync_pet_room(self.pets.room());
            // L046: a paid deed grants this character's lot in the housing session; the order
            // debits only after that grant commits, and both land in the one gameplay save.
            let housing = &mut self.housing;
            let outcome = shop.handle_marketplace(inner, busy, &mut |deed, commit| {
                housing.as_mut()?.grant_deed(character.guid, deed, commit)
            })?;
            if outcome.changed {
                self.inventory = shop.inventory().clone();
            }
            // T486: a bought pet bundle becomes a pet in `handle_npc_packet`, as a coin buy does.
            let mut out = Outcome {
                replies: outcome.replies,
                changed: outcome.changed,
                granted_items: outcome.granted,
                ..Outcome::default()
            };
            self.note_marketplace(inner, &mut out);
            if at_offer && out.changed {
                self.use_bought_boosts(inner, character, now_ms, &mut out)?;
            }
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn npc_merchant_buy_66_43(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
    ) -> io::Result<Option<Outcome>> {
        if inner.starts_with(&[66, 0, 43, 0]) {
            let Ok(request) = npc_interaction::decode_merchant_buy_66_43(inner) else {
                return Ok(Some(Outcome {
                    replies: vec![crate::coin_shop::merchant_buy_result_packet(false)],
                    ..Outcome::default()
                }));
            };
            // (R) The Lua callsite uses its first argument as the item key, its fifth as
            // quantity, and the generated request id as the transaction key. Client price is
            // ignored; stores.json supplies the authoritative local Coin price.
            let item_id = i32::try_from(request.initial_dwords[0]).unwrap_or(-1);
            let quantity = request.trailing_dwords[0];
            let transaction_id = request.trailing_dwords[2];
            // The name window's Buy Name comes here too, always with quantity 0, which no ordinary
            // buy has, and with the shop's selected bundle, whichever that is. It is refused
            // before any shop sees it: names are not sold, nor is that bundle instead.
            self.name_window &= quantity == 0;
            if self.name_window {
                return Ok(Some(Outcome {
                    replies: vec![
                        crate::coin_shop::merchant_buy_result_packet(false),
                        crate::guilds::end_name_purchase(),
                        chat::system(NO_NAMES_SOLD),
                    ],
                    ..Outcome::default()
                }));
            }
            // F3: the Station Cash window a display opened buys its bundle with Station Cash.
            let busy = self.activity_busy();
            // Both buys below adopt the shop's inventory, so it starts from the live bag.
            if let Some(shop) = self.npc_coin_shop.as_mut() {
                shop.sync_inventory(self.inventory.clone());
            }
            let housing = &mut self.housing;
            if let Some(shop) = self.npc_coin_shop.as_mut()
                && let Some(paid) = shop.buy_open_bundle(
                    request.initial_dwords[0],
                    quantity,
                    transaction_id,
                    busy,
                    &mut |deed, commit| housing.as_mut()?.grant_deed(character.guid, deed, commit),
                )
            {
                if paid.changed {
                    self.inventory = shop.inventory().clone();
                }
                return Ok(Some(Outcome {
                    replies: paid.replies,
                    changed: paid.changed,
                    granted_items: paid.granted,
                    ..Outcome::default()
                }));
            }
            let Some(interaction) = &self.npc_interaction else {
                return Ok(Some(Outcome {
                    replies: vec![crate::coin_shop::merchant_buy_result_packet(false)],
                    ..Outcome::default()
                }));
            };
            let refusal_code = interaction
                .validate_merchant_item_66_43(item_id, character.zone_id, character.position)
                .err()
                .map(|error| {
                    if error == npc_interaction::NpcInteractionError::InvalidOption {
                        crate::coin_shop::RESULT_INVALID_ITEM
                    } else {
                        crate::coin_shop::RESULT_INVALID_MERCHANT
                    }
                })
                .or_else(|| (!self.vendor_rank_eligible(item_id)).then_some(crate::coin_shop::RESULT_FAILURE))
                .or_else(|| self.vehicle_buy_refusal(item_id, quantity));
            let Some(shop) = &mut self.npc_coin_shop else {
                return Ok(Some(Outcome {
                    replies: vec![crate::coin_shop::merchant_buy_result_packet(false)],
                    ..Outcome::default()
                }));
            };
            shop.sync_pet_room(self.pets.room());
            let outcome = if let Some(result_code) = refusal_code {
                shop.refuse_vendor_buy(transaction_id, result_code)
            } else {
                match shop.buy_vendor(transaction_id, item_id, quantity) {
                    Ok(outcome) => outcome,
                    Err(_) => shop.refuse_vendor_buy(
                        transaction_id,
                        crate::coin_shop::RESULT_SERVICE_UNAVAILABLE,
                    ),
                }
            };
            self.inventory = shop.inventory().clone();
            // A kart bought from a mechanic is a loadout at once (kart_garage.rs).
            let mut adopted = Outcome::default();
            if outcome.changed {
                self.adopt_vehicles(&mut adopted, Some(item_id));
            }
            npc_event(serde_json::json!({
                "event": "shop_txn",
                "subtype": 43,
                "item_id": item_id,
                "quantity": quantity,
                "outcome": if outcome.result_code == crate::coin_shop::RESULT_SUCCESS {
                    "accepted"
                } else {
                    "refused"
                },
                "result": outcome.result_code
            }));
            let mut replies = outcome.replies;
            replies.extend(adopted.replies);
            return Ok(Some(Outcome {
                replies,
                changed: outcome.changed || adopted.changed,
                granted_items: outcome.granted,
                ..Outcome::default()
            }));
        }
        Ok(None)
    }

    /// Switches to Kart Driver and enters the track. Shared by the developer `realm race` command
    /// and the ordinary NPC menu choice; the caller has already checked admission and `busy`.
    pub(super) fn begin_kart_race(&mut self, character: &CharacterState) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if self.kart_entry.as_ref().is_some_and(|kart| {
            kart.vehicles().is_some()
                && kart.state().loadouts.active[0] != 0
                && kart.owned_choice(&self.inventory, 1).is_none()
        }) {
            out.replies.push(chat::system("Check your kart and its parts in the garage before racing."));
            return Ok(out);
        }
        let profiles = self
            .profiles
            .as_mut()
            .ok_or_else(|| invalid("kart entry requires class content"))?;
        let previous_job = profiles.active();
        let outfit_before = self.inventory.profile_attachments(previous_job)?;
        // (R) First use still unlocks Kart Driver for saves that predate trainers; the
        // option is idempotent. W176 also offers the job from a trainer. L936: the player
        // stays a Kart Driver after the race (client 101319; the retail race clips).
        let first_time = profiles.unlock(48)?;
        profiles.activate(48)?;
        if first_time {
            self.give_starter_outfit(48, false, &mut out)?;
        }
        self.ensure_outfit(48, &mut out)?;
        self.refresh_npc_quest_eligibility(current_unix_seconds());
        // Last, after the outfit repair: the 38/21 attachment list comes from what
        // the player wears now (client reader `0x0091b080`).
        out.replies.insert(
            0,
            self.profiles
                .as_ref()
                .ok_or_else(|| invalid("kart entry requires class content"))?
                .activation(48, &self.inventory)?,
        );
        self.announce_profile_outfit(character.guid, &outfit_before, previous_job != 48, &mut out)?;
        let Some(kart) = self.kart_entry.as_mut() else {
            return Err(invalid("kart entry requires kart content"));
        };
        let (replies, scene) = kart.begin(character)?;
        out.replies.extend(replies);
        out.scene_zoning = Some(scene);
        out.changed = true;
        Ok(out)
    }

    /// W160 (R): start the fishing round the chosen guide offers. The caller stages `self`, so a
    /// refusal (a chat line, `changed` false) leaves the player exactly as they were.
    pub(super) fn begin_fishing(
        &mut self,
        gate: u64,
        character: &CharacterState,
    ) -> io::Result<Outcome> {
        use crate::fishing_service::{EntryDenied, FISHERMAN_PROFILE};
        let mut out = Outcome::default();
        let busy = self.activity_busy();
        let Some(spots) = self.fishing_spots.clone() else {
            out.replies
                .push(chat::system(EntryDenied::Unavailable.message()));
            return Ok(out);
        };
        if self.profiles.is_none() {
            out.replies
                .push(chat::system(EntryDenied::Unavailable.message()));
            return Ok(out);
        }
        // L936: the trip switches the player into Fisherman (unlocking it on first use) and the
        // job stays after the trip. The switch comes before the reward snapshot, so the round's
        // payout adopts the Fisherman as the active job; a refused entry below changes nothing,
        // because the caller stages `self` and `out.changed` stays false. L933: the switch dresses
        // the job from the release's Fisherman kit (`ensure_outfit`); `ensure_job_gear` below arms it.
        let mut switch = Outcome::default();
        // A first switch hands the starter kit; a bag with no room refuses the trip whole (the
        // caller drops the staged clone, so nothing commits).
        if self
            .enter_activity_job(FISHERMAN_PROFILE, character.guid, &mut switch)
            .is_err()
        {
            out.replies.push(chat::system(
                "Make room in your bag for your fishing gear first.",
            ));
            return Ok(out);
        }
        let level = self.job_level(FISHERMAN_PROFILE);
        // (R) Same bag floor as quest turn-ins: never below what the player already holds.
        let rewards = self.reward_snapshot();
        match self.fishing.enter(
            &spots,
            gate,
            character.guid,
            character.zone_id,
            character.position,
            busy,
            level,
            rewards,
        ) {
            Ok(change) => {
                // The trip start may set an in-place round's replies wholesale, so the switch's
                // activation goes in front afterwards.
                self.start_fishing_trip(change, character, &mut out);
                out.replies.splice(0..0, switch.replies);
                out.nearby.extend(switch.nearby);
                // L933: the cast needs a rod in slot 7 of the active job (client 00b6c290). A bag
                // with no room for the gear refuses the trip whole (nothing commits).
                if self.ensure_job_gear(FISHERMAN_PROFILE, &mut out).is_err() {
                    out = Outcome::default();
                    out.replies.push(chat::system(
                        "Make room in your bag for your fishing gear first.",
                    ));
                }
            }
            Err(denied) => out.replies.push(chat::system(denied.message())),
        }
        Ok(out)
    }

    /// `load` for a live session: the gateway's way in.
    pub fn load_session(
        directory: &std::path::Path,
        state: Option<GameplayState>,
    ) -> io::Result<Self> {
        let mut game = Self::load(directory, state)?;
        game.open_quests_directly();
        Ok(game)
    }

    /// A click opens straight on the quest window; only the gateway turns this on.
    /// ponytail: about 60 older test files walk the dialogue-row flow through `Gameplay::load`.
    /// Move them to the direct flow, then delete `direct_quests` and the row path it guards.
    pub fn open_quests_directly(&mut self) {
        self.direct_quests = true;
        if let Some(engine) = &mut self.npc_quests {
            engine.drop_open_offer();
        }
    }

    /// The Talk arm of one 26/10 choice. Quest events and the named turn-in run before
    /// the dialogue packet; this only reads the menu, after those events, so no guard is
    /// held across a service call or a save.
    fn talk_to_npc(
        &mut self,
        runtime_guid: u64,
        key: u64,
        option_id: i32,
        mut context: DialogueContext,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let zone_id = character.zone_id;
        self.open_big_present(key, out);
        if self.direct_quests
            && let Some(engine) = &mut self.npc_quests
        {
            engine.drop_open_offer();
        }
        let pending_before = self
            .npc_quests
            .as_ref()
            .and_then(|engine| engine.state().pending_turnin);
        // T543: read the open step's conversation before `on_event` completes it.
        let conversation = self
            .npc_quests
            .as_ref()
            .and_then(|engine| engine.conversation_for_talk(key));
        // T786: a delivery step takes its items and credits itself in one transaction; a
        // shortfall leaves one chat line and everything else to the Talk below.
        let delivery = self.take_delivery(key, out)?;
        if let Some(line) = delivery {
            context.body_string_id = Some(line);
        }
        if let Some(engine) = &mut self.npc_quests {
            let quest =
                engine.on_event(crate::quest_engine::QuestEvent::TalkToNpc { npc_id: key })?;
            // A completed talk step speaks its own line (Shakey's bubble was
            // blank in native run 215840), never another quest's offer (A51).
            if let Some(line) = engine.step_dialogue_for(&quest, context.body_string_id) {
                context.body_string_id = Some(line);
            }
            self.append_npc_quest_outcome_synced(quest, out)?;
        }
        let pending_after = self
            .npc_quests
            .as_ref()
            .and_then(|engine| engine.state().pending_turnin);
        if let Some(quest_id) = pending_before {
            // Reopening is allowed only at the actor that opened the screen; a
            // different actor gets no packet and the pending state is untouched.
            if let Some(engine) = &self.npc_quests {
                let result = engine.reopen_turnin(quest_id, key);
                self.append_npc_quest_outcome(result, out)?;
            }
        } else if pending_after.is_none() {
            // `on_event` opens the screen itself when this Talk completed the
            // quest; beginning the same turn-in again would queue a second 49/13.
            let target_quest = self.npc_quests.as_ref().and_then(|engine| {
                self.npc_interaction
                    .as_ref()?
                    .named_target_quest_for_talk(key, engine)
            });
            if let Some(quest_id) = target_quest
                && let Some(engine) = &mut self.npc_quests
            {
                let result = engine.begin_named_target_turnin(quest_id, key);
                self.append_npc_quest_outcome(result, out)?;
            }
        }
        let already_offering = out
            .replies
            .iter()
            .any(|packet| packet.starts_with(&[49, 0, 1, 0]));
        let turning_in = out
            .replies
            .iter()
            .any(|packet| packet.starts_with(&[49, 0, 13, 0]));
        // A new dialogue replaces both the old response and any held end screen.
        self.pending_quest_choice = None;
        self.pending_choice_packets.clear();
        // Clicking an NPC opens straight on its quest window, which draws its own speech bubble
        // (`XzhxhHmpXfs` 0-2 s: Uncle Irving's marker, then his card). Only an NPC with other
        // topics to offer keeps the dialogue, with the quest as one of its rows.
        let lone = self.direct_quests && context.explainer_topics.is_empty();
        let offer_outcome = if already_offering {
            "offer"
        } else if turning_in && lone {
            for packet in &mut out.replies {
                if packet.starts_with(&[49, 0, 13, 0]) {
                    patch_npc_actor(packet, runtime_guid);
                }
            }
            "offer"
        } else if turning_in {
            // Same shape as the offer: the 49/13 end screen opens from a
            // dialog choice (run 202324 drew it over the open dialog).
            let (held, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut out.replies)
                .into_iter()
                .partition(|packet| packet.starts_with(&[49, 0, 13, 0]));
            out.replies = rest;
            let quest_id = held.first().and_then(|packet| crate::le::u32(packet, 14));
            match quest_id {
                Some(quest_id) => {
                    self.pending_quest_choice = Some((runtime_guid, key, quest_id));
                    self.pending_choice_packets = held;
                    "quest_choice"
                }
                None => {
                    out.replies.extend(held);
                    "dialogue"
                }
            }
        } else if key == mitch::MITCH && self.listening_for_mitch(character) {
            if self.mitch_needs_disguise() {
                context.body_string_id = Some(412535);
                "mitch_choice"
            } else {
                context.body_string_id = Some(411008);
                "mitch_reminder"
            }
        } else if conversation.as_ref().is_some_and(|talk| talk.complete_after_dialogue) {
            // Only the final answer advances this step. A new offer from the same
            // giver must not replace the required conversation on every Talk.
            "dialogue"
        } else {
            // (R) The client leaves the 26/10-to-quest action unresolved; W67 chooses
            // Talk as the server action that starts the separate 49/1 quest window.
            let active = self.active_profile();
            let quest_id = self.npc_quests.as_ref().and_then(|engine| {
                self.npc_interaction
                    .as_ref()?
                    .offerable_quest_for_talk_as(key, engine, active)
            });
            // Native runs 200411/201127: the offer window must sit on an
            // open NPC dialog, and the server's 26/4 EndDialog after the
            // reply restores camera and HUD. The quest is therefore a
            // dialog choice; choosing it (26/6) sends the 49/1 offer.
            match quest_id {
                // Cella asks which way to help before opening either card, even
                // with direct offers on. A non-Chef can take the harvest card alone.
                Some(COOK_GUMBO | HARVEST_GUMBO) if self.npc_quests.as_ref().is_some_and(|e| {
                    e.can_offer(COOK_GUMBO, key) && e.can_offer(HARVEST_GUMBO, key)
                }) => {
                    self.pending_quest_choice = Some((runtime_guid, key, COOK_GUMBO));
                    context.body_string_id = Some(389671);
                    "gumbo_choice"
                }
                // Keep a delivery reply visible, with other offers (e.g. Bears on
                // the Loose!) as choices rather than an unrelated full-screen card.
                Some(quest_id) if lone && delivery.is_none() => {
                    if let Some(engine) = self.npc_quests.as_mut() {
                        let result = engine.offer(quest_id, key);
                        self.append_npc_quest_outcome(result, out)?;
                    }
                    for packet in &mut out.replies {
                        if packet.starts_with(&[49, 0, 1, 0]) {
                            patch_npc_actor(packet, runtime_guid);
                        }
                    }
                    "offer"
                }
                Some(quest_id) => {
                    self.pending_quest_choice = Some((runtime_guid, key, quest_id));
                    "quest_choice"
                }
                None => "dialogue",
            }
        };
        let quest_choice = match (offer_outcome, self.pending_quest_choice) {
            ("mitch_choice", _) => Some(mitch::yes_row()),
            ("gumbo_choice", _) => Some(npc_interaction::quest_dialogue_choice(389675)),
            ("quest_choice", Some((_, _, quest_id))) => {
                let title = self
                    .npc_quests
                    .as_ref()
                    .and_then(|engine| engine.title_string_id(quest_id))
                    .unwrap_or(0);
                Some(npc_interaction::quest_dialogue_choice(title))
            }
            _ => None,
        };
        // T543: a Talk at a step with lines starts its conversation instead of the
        // single-line dialog. Quest offers and turn-in dialogs keep their own path,
        // so their windows are unchanged.
        let mut started_conversation = false;
        if offer_outcome == "dialogue" {
            if let Some(talk) = conversation {
                let packet = self.start_quest_conversation(talk, runtime_guid, key, zone_id)?;
                out.replies.push(packet);
                started_conversation = true;
            }
        }
        if !started_conversation {
            let (mut rows, pages) = npc_interaction::dialogue_rows(&context, quest_choice);
            if offer_outcome == "gumbo_choice" {
                rows.insert(1, npc_interaction::dialogue_choice_row(HARVEST_RESPONSE, 389680));
            }
            // rc-0136: never an empty box (body 0). The step's line or the greeting, else the
            // quest line, else the person's own idle line, else "Hello!". A talk that offers or
            // takes something never uses an idle line.
            let idle = offer_outcome == "dialogue";
            let body = (context.body_string_id.filter(|id| *id != 0))
                .or_else(|| self.npc_quests.as_ref()?.talk_line(key))
                .or_else(|| {
                    let people = self.npc_interaction.as_mut().filter(|_| idle)?;
                    people.next_idle_line(key)
                })
                .unwrap_or(NO_OFFER_LINE);
            let mut dialogue = dialogue_packet_rows(body, rows.clone())
                .map_err(|_| invalid("NPC dialogue could not be encoded"))?;
            patch_npc_actor(&mut dialogue, runtime_guid);
            self.last_npc_dialogue = Some((zone_id, runtime_guid, key, dialogue.clone()));
            // A quest offer is shown alone, like the original: the 49/1 window
            // draws its own speech bubble. (Earlier runs were silently ignored
            // because 49/1 was 120 bytes, not for lack of a 26/3; a leading 26/3
            // left a blank bubble and "Goodbye" behind the quest window.)
            if offer_outcome != "offer" {
                // T773: only the rows the client actually received can answer a 26/6.
                if let Some(interaction) = self.npc_interaction.as_mut() {
                    interaction.record_dialogue(runtime_guid, rows, pages);
                }
                out.replies.push(dialogue);
            }
        }
        let reason = if matches!(offer_outcome, "offer" | "gumbo_choice" | "mitch_choice" | "mitch_reminder")
            || offer_outcome == "quest_choice" && !turning_in
        {
            None
        } else if turning_in {
            Some("quest_turnin")
        } else if self.npc_quests.is_none() {
            Some("quest_engine_unavailable")
        } else {
            Some("no_eligible_quest")
        };
        let mut event =
            select_event_with_reason(runtime_guid, Some(key), option_id, offer_outcome, reason);
        if reason == Some("no_eligible_quest") {
            // A giver whose quest only a full log holds back says so, on screen and in chat.
            let full = |engine: &crate::quest_engine::QuestEngine| {
                (self.npc_interaction.iter().flat_map(|people| people.quest_candidates(key, engine)))
                    .any(|quest| engine.only_log_is_full(quest, key))
            };
            if self.npc_quests.as_ref().is_some_and(full) {
                let text = crate::quest_engine::QuestDenial::Limit.message().unwrap_or_default();
                out.replies.push(crate::chat::broadcast(text));
            }
            event["quests"] = self.npc_offer_blocks(key);
        }
        npc_event(event);
        Ok(())
    }

    /// rc-0136: each quest this giver could offer and why it does not, for the operator's
    /// `no_eligible_quest` line (job not learned or too low, level, the prerequisites still
    /// missing, a live event off, already done ...): `[{"quest_id", "reason", ...}]`.
    pub fn npc_offer_blocks(&self, npc_id: u64) -> serde_json::Value {
        let (Some(engine), Some(interaction)) = (&self.npc_quests, &self.npc_interaction) else {
            return serde_json::Value::Array(Vec::new());
        };
        let rows = interaction
            .quest_candidates(npc_id, engine)
            .into_iter()
            .map(|quest_id| {
                let mut row = (engine.offer_block(quest_id, npc_id)).map_or_else(
                    || serde_json::json!({"reason": "offerable"}),
                    |b| serde_json::json!(b),
                );
                if let Some(row) = row.as_object_mut() {
                    row.insert("quest_id".into(), quest_id.into());
                }
                row
            });
        rows.collect()
    }

    /// T543: install the cursor and return its first 26/3. The actor is patched to the
    /// runtime GUID the client clicked, like every other server-built NPC packet.
    fn start_quest_conversation(
        &mut self,
        talk: crate::quest_dialogue::TalkDialogue,
        actor_id: u64,
        npc_id: u64,
        zone_id: u32,
    ) -> io::Result<Vec<u8>> {
        let conversation = crate::quest_dialogue::Conversation::start(&talk.lines)
            .ok_or_else(|| invalid("a quest conversation needs a line"))?;
        let line = conversation
            .line()
            .ok_or_else(|| invalid("a quest conversation needs a line"))?;
        let mut packet = conversation_packet(line)
            .map_err(|_| invalid("NPC conversation could not be encoded"))?;
        patch_npc_actor(&mut packet, actor_id);
        self.last_npc_dialogue = Some((zone_id, actor_id, npc_id, packet.clone()));
        self.quest_conversation = Some(crate::quest_dialogue::OpenConversation {
            quest_id: talk.quest_id,
            objective_id: talk.objective_id,
            npc_id,
            actor_id,
            complete_after_dialogue: talk.complete_after_dialogue,
            conversation,
        });
        Ok(packet)
    }
}

/// The stable `npc_menu`/`npc_select` trace reason for a refused click or choice. Fixed names
/// keep a native log searchable and tell an out-of-range click from a stale or unoffered row;
/// `Debug` would rename the value with the variant.
fn refusal_reason(error: &npc_interaction::NpcInteractionError) -> &'static str {
    use npc_interaction::NpcInteractionError;
    match error {
        NpcInteractionError::UnknownNpc => "unknown_npc",
        NpcInteractionError::OutOfRange => "out_of_range",
        NpcInteractionError::WrongZone => "wrong_zone",
        NpcInteractionError::MissingPosition => "missing_position",
        NpcInteractionError::NoInteraction => "no_interaction",
        NpcInteractionError::NoOpenShop => "no_open_shop",
        NpcInteractionError::InvalidOption => "invalid_option",
        NpcInteractionError::WrongMerchant => "wrong_merchant",
        NpcInteractionError::InvalidPacket => "invalid_packet",
        NpcInteractionError::NeedsQuestEngine => "quest_engine_unavailable",
        NpcInteractionError::CoinShop(_) => "coin_shop_error",
    }
}

/// One `npc_select` telemetry row for the reason-less outcomes (shop, race, derby, fish
/// and learn): the five-key shape the old literals emitted.
fn select_event(
    guid: u64,
    content_key: Option<u64>,
    option: i32,
    outcome: &str,
) -> serde_json::Value {
    serde_json::json!({
        "event": "npc_select",
        "guid": guid,
        "content_key": content_key,
        "option": option,
        "outcome": outcome
    })
}

/// One `npc_select` row that carries `reason`; `None` serializes as null, as the old
/// Talk and quest outcomes did.
fn select_event_with_reason(
    guid: u64,
    content_key: Option<u64>,
    option: i32,
    outcome: &str,
    reason: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "event": "npc_select",
        "guid": guid,
        "content_key": content_key,
        "option": option,
        "outcome": outcome,
        "reason": reason
    })
}

/// The extra event a shop choice emits next to its `npc_select` row.
fn shop_open_event(guid: u64, content_key: u64, item_count: usize) -> serde_json::Value {
    serde_json::json!({
        "event": "shop_open",
        "guid": guid,
        "content_key": content_key,
        "item_count": item_count
    })
}

/// Point a server-built NPC packet at the runtime actor the client knows. This is one
/// helper because all three packet families carry the same actor bytes but in different
/// positions; each family is documented here:
/// - 26/3 ShowDialog: the dialog camera target (`ControllerDialog`, switched in by
///   `ReplacePointerAtECAndDispatch` `008d2ba0`) at dwords 2-3 of the leading four
///   (`ShowDialogFromPacket` `009f5ae0` reads object +0x18/+0x1c), so it zooms in on
///   the NPC with the bubble to their left. A zero target falls back to the player
///   (native run 230409, Frida `dialog_camera` hooks).
/// - 49/1 QuestInfo: the actor after the reward bundle, i.e. the packet's last 14
///   bytes start with it (dispatcher `00c7cea2` passes object +0xe0/+0xe4).
/// - 49/13 QuestEnd: the turn-in speaker at offset 6, not the dialog camera. Its
///   `ReadFields` (`00c7b990`) reads the 6-byte prefix, then this 8-byte actor, and
///   `ShowQuestEndScreen` (`00a95420`) resolves it through the client actor table
///   (`00984960`). A quest Talk event names the content NPC key, which differs from
///   the runtime actor for an extra-spawn NPC bound through a `content_key`; the
///   held screen is patched here when 26/6 releases it.
/// Gives the HUD back after the quest window (`00a99220`, `ScriptsBase.lua:15700`).
pub(super) const DISMISS_QUEST_26_29: [u8; 4] = [26, 0, 29, 0];
/// (R) Stock `Global.Text.139503` "Hello!": the Talk body of an NPC with no greeting, no quest
/// line and no row in `townsfolk_lines.json`. A 26/3 body of 0 is an empty text box (rc-0136
/// recheck: Rizzle, Vladimir).
const NO_OFFER_LINE: u32 = 139_503;

pub(super) fn patch_npc_actor(packet: &mut [u8], npc_guid: u64) {
    let guid = npc_guid.to_le_bytes();
    if packet.starts_with(&[26, 0, 3, 0]) && packet.len() >= 20 {
        packet[12..20].copy_from_slice(&guid);
    } else if packet.starts_with(&[49, 0, 1, 0]) && packet.len() >= 14 {
        let at = packet.len() - 14;
        packet[at..at + 8].copy_from_slice(&guid);
    } else if packet.starts_with(&[49, 0, 13, 0]) && packet.len() >= 14 {
        packet[6..14].copy_from_slice(&guid);
    }
}

pub(super) fn dialogue_packet(
    context: &DialogueContext,
) -> Result<Vec<u8>, npc_interaction::NpcInteractionError> {
    // The body field is a locale greeting when one is recovered; it is never the NPC name.
    // T773: a greeter's tips rows follow the greeting, subject to the client window's
    // five-button budget (`npc_interaction::dialogue_rows`).
    let (rows, _) = npc_interaction::dialogue_rows(context, None);
    dialogue_packet_rows(context.body_string_id.unwrap_or(0), rows)
}

/// T543: one conversation line. Its rows are numbered from 1 and it carries no
/// Goodbye row; the last line's own button leaves.
fn conversation_packet(
    line: &crate::quest_dialogue::DialogueLine,
) -> Result<Vec<u8>, npc_interaction::NpcInteractionError> {
    dialogue_packet_rows(line.text_id, line.response_rows())
}

/// Encode one 26/3 with the existing body and choice fields. Both the single-line
/// NPC dialog and a quest conversation call this, so the writer layout cannot drift.
pub(super) fn dialogue_packet_rows(
    body_string_id: u32,
    choices: Vec<[u32; 5]>,
) -> Result<Vec<u8>, npc_interaction::NpcInteractionError> {
    npc_interaction::encode_dialogue_26_3(&npc_interaction::DialoguePacket26_3 {
        initial_dwords: [body_string_id, 0, 0, 0],
        initial_flag: false,
        initial_float_bits: 0,
        choices,
        choice_vectors: [[0; 4]; 2],
        vector_flag: false,
        final_vector: [0; 4],
        float_after_vector_bits: 0,
        final_flags: [false; 3],
        final_float_bits: 0,
        final_dword: 0,
    })
}

/// Build the coin merchant window: the 35/37 definition updates the client needs, then the
/// 165/10 merchant list. Returns the packets and the listed item ids (the shop-open event's count,
/// and the stock the window's 165/8 asks for).
///
/// The client's `MerchantSellInventoryDataSource` resolves every row through its item definition
/// cache and displays the definition's coin purchase price (`+0x24`, serialized dword 7), not a
/// price in the merchant row. A row the login catalogue did not carry is pushed so the window
/// can render it; a cached row whose price differs from `stores.json` is replaced
/// (`00a3c290` overwrites by id), keeping the server the price authority.
///
/// T434: the same batch carries the Sell tab's Worth. The tab lists each owned item at its
/// definition's ResellValue (`00cf08d0`, `00a6e5f0` case 27), so an owned definition that shows
/// something other than what 165/5 pays is pushed with `CoinShop::sell_worth_override`. One
/// record per id carries both patches: the batch refuses two different rows for one id.
fn coin_merchant_packets(
    window: &MerchantWindow,
    game: &Gameplay,
    now_ms: u64,
) -> Result<(Vec<Vec<u8>>, Vec<i32>), npc_interaction::NpcInteractionError> {
    let inventory = &game.inventory;
    let shop = game.npc_coin_shop.as_ref();
    let mut definitions = BTreeMap::new();
    let mut entries = Vec::new();
    for item in &window.items {
        // The stock list is the buy list: a row without a purchase price cannot be bought.
        let Some(price) = item.purchase_price_coins else {
            continue;
        };
        if !inventory.has_definition(item.item_id) {
            continue;
        }
        // T529: do not advertise a row the coin store refuses (an unbound pet item, a ride, a
        // house lot). The same `sale_block` gate decides the buy, so the window and the request
        // cannot disagree.
        if shop.is_some_and(|shop| shop.sale_block(item.item_id).is_some()) {
            continue;
        }
        let presentation = inventory
            .presentation(item.item_id)
            .map_err(|_| npc_interaction::NpcInteractionError::InvalidPacket)?;
        if let Some(quote) = shop.and_then(|shop| shop.quote_override(item.item_id)) {
            let mut record = inventory.definition_record(item.item_id)
                .ok_or(npc_interaction::NpcInteractionError::InvalidPacket)?.to_vec();
            quote.write(&mut record);
            definitions.insert(item.item_id, record);
        } else if !inventory.definition_was_captured(item.item_id)
            || inventory.definition_coin_price(item.item_id) != Some(price)
            || crate::coin_shop::quest_stock(item.item_id)
        {
            let record = crate::coin_shop::merchant_quote(inventory, item.item_id, price)
                .ok_or(npc_interaction::NpcInteractionError::InvalidPacket)?;
            definitions.insert(item.item_id, record);
        }
        let members_only = shop.is_some_and(|shop| shop.members_only_pet(item.item_id));
        entries.push(npc_interaction::MerchantEntryV2 {
            item_id: item.item_id as u32,
            icon_id: u32::try_from(presentation.icon_id).unwrap_or(0),
            tint_value: u32::try_from(presentation.icon_tint).unwrap_or(0),
            name_id: u32::try_from(presentation.name_id).unwrap_or(0),
            description_id: u32::try_from(presentation.description_id).unwrap_or(0),
            // Unlimited server stock; the client's display of 0 is unverified (R).
            quantity_available: 0,
            members_only,
            field_7: 0,
            first_item_id: 0,
            available_tint_group_id: item.tint_group_id,
            can_buy: (!members_only || shop.is_some_and(|shop| shop.member_now()))
                && game.vendor_rank_eligible(item.item_id),
        });
    }
    // ponytail: one batch bounded by the bag (MAX_ITEMS), like the login catalogue, and one
    // linear `stores.json` lookup per owned definition; split the batch as
    // `coin_shop::item_definitions` does, or index the store by id, if a bag outgrows them.
    let owned: BTreeSet<i32> = inventory
        .state()
        .items
        .iter()
        .map(|item| item.definition_id)
        .collect();
    for id in owned {
        let (Some(worth), Some(base)) = (
            shop.and_then(|shop| shop.sell_worth_override(id)),
            inventory.definition_record(id),
        ) else {
            continue;
        };
        let record = definitions.entry(id).or_insert_with(|| base.to_vec());
        if let Some(quote) = shop.and_then(|shop| shop.quote_override(id)) {
            quote.write(record);
        }
        crate::inventory::set_resell_value(record, worth)
            .ok_or(npc_interaction::NpcInteractionError::InvalidPacket)?;
    }
    let stock: Vec<i32> = entries.iter().map(|entry| entry.item_id.cast_signed()).collect();
    let mut packets = Vec::new();
    if !definitions.is_empty() {
        let definitions: Vec<_> = definitions.into_values().collect();
        packets.push(
            crate::inventory_v2_fixes::encode_definition_batch_v2(&definitions, &[])
                .map_err(|_| npc_interaction::NpcInteractionError::InvalidPacket)?,
        );
    }
    let npc = window.npc_id;
    packets.push(npc_interaction::encode_coin_merchant_list_165_10(
        &npc_interaction::MerchantGroupV2 {
            // [record scalar, pair 1, merchant GUID low/high, scalar 2, unused].
            fields: [now_ms as u32, 0, 0, npc as u32, (npc >> 32) as u32, 0, 0],
            entries,
        },
    )?);
    Ok((packets, stock))
}

pub(super) fn quest_offer_packet(
    engine: &crate::quest_engine::QuestEngine,
    quest_id: u32,
) -> Result<Vec<u8>, npc_interaction::NpcInteractionError> {
    quest_offer_packet_with(engine, quest_id, None)
}

pub(super) fn quest_offer_packet_with(
    engine: &crate::quest_engine::QuestEngine,
    quest_id: u32,
    intro_override: Option<u32>,
) -> Result<Vec<u8>, npc_interaction::NpcInteractionError> {
    // The 49/1 reader's common-prefix dword is the quest ID. Subsequent fields
    // feed ShowQuestStartScreen in client order. Locale IDs come from reviewed
    // split content; missing IDs and offer policy are reconstructed (R). Lua
    // QuestStartHandler supplies its own card icon (454), Show Details and the
    // Accept/Decline buttons, so none are synthesized into this payload.
    let title_id = engine.title_string_id(quest_id).unwrap_or(0);
    // The speech line: `ShowQuestStartScreen` (0x00a94be0) formats this id as
    // QuestNpcIntroTextMessage, and 0 leaves the client's default "Can you help me?" (8125).
    // A quest whose client strings hold no offer line says its own description instead (R).
    let intro = (engine.intro_text_string_id(quest_id))
        .or_else(|| engine.description_string_id(quest_id))
        .unwrap_or(0);
    npc_interaction::encode_quest_offer_49_1(&npc_interaction::QuestOfferPacket49_1 {
        quest_id,
        intro_text_string_id: intro_override.unwrap_or(intro),
        // Slot order probe-verified in native run 143124: dword 3 is the card
        // title and dword 4 the description; dwords 2 and 5 are not shown.
        field_2: title_id,
        name_string_id: title_id,
        description_string_id: engine.details_string_id(quest_id).unwrap_or(0),
        field_5: title_id,
        members_only: engine.members_only(quest_id),
        // The 49/1 card and the 49/13 end screen read the same ClientRewardBundle
        // (`sub_8E7930`, client 0x008e7930; 49/1 reader 0x00c7b7a0): the quest's
        // authored coins, summed job-XP stars and counted display rows. Display only;
        // the 49/14 turn-in still pays.
        reward_bundle_body: engine
            .quest_reward_bundle(quest_id)
            .map_err(|_| npc_interaction::NpcInteractionError::InvalidPacket)?,
        trailing_dwords: [0; 2],
        trailing_float_bits: 0,
        trailing_flags: [false; 2],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn keys(value: &serde_json::Value) -> BTreeSet<&str> {
        value
            .as_object()
            .expect("an event is a JSON object")
            .keys()
            .map(String::as_str)
            .collect()
    }

    /// The five-key rows for the choices that have no reason today.
    #[test]
    fn select_event_keeps_the_five_key_reasonless_outcomes() {
        let keys5 = BTreeSet::from(["event", "guid", "content_key", "option", "outcome"]);
        for outcome in ["shop", "race", "derby", "fish", "learn"] {
            let event = select_event(9, Some(11), 2, outcome);
            assert_eq!(keys(&event), keys5, "{outcome}");
            assert!(
                !event.as_object().unwrap().contains_key("reason"),
                "{outcome} gained a reason field"
            );
            assert_eq!(event["event"], "npc_select", "{outcome}");
            assert_eq!(event["guid"], 9, "{outcome}");
            assert_eq!(event["content_key"], 11, "{outcome}");
            assert_eq!(event["option"], 2, "{outcome}");
            assert_eq!(event["outcome"], outcome);
        }
    }

    /// The six-key rows keep `reason`: null for the old null outcomes, a name otherwise.
    #[test]
    fn select_event_with_reason_keeps_null_versus_named() {
        let keys6 = BTreeSet::from([
            "event",
            "guid",
            "content_key",
            "option",
            "outcome",
            "reason",
        ]);
        let unknown = select_event_with_reason(7, None, 3, "none", Some("unknown_runtime_guid"));
        assert_eq!(keys(&unknown), keys6);
        assert_eq!(unknown["event"], "npc_select");
        assert_eq!(unknown["guid"], 7);
        assert!(unknown["content_key"].is_null());
        assert_eq!(unknown["option"], 3);
        assert_eq!(unknown["outcome"], "none");
        assert_eq!(unknown["reason"], "unknown_runtime_guid");

        for (outcome, reason) in [
            ("refused", Some("busy")),
            ("offer", None),
            ("dialogue", None),
            ("quest_choice", Some("no_eligible_quest")),
            ("quest_turnin", Some("quest_turnin")),
            ("none", Some("npc_content_unavailable")),
            ("none", Some("out_of_range")),
            ("none", Some("quest_engine_unavailable")),
        ] {
            let event = select_event_with_reason(9, Some(11), 2, outcome, reason);
            assert_eq!(keys(&event), keys6, "{outcome}");
            assert_eq!(event["content_key"], 11, "{outcome}");
            assert_eq!(event["outcome"], outcome, "{outcome}");
            assert_eq!(event["reason"].as_str(), reason, "{outcome}");
            if reason.is_none() {
                assert!(event["reason"].is_null(), "{outcome}");
            }
        }
    }

    #[test]
    fn shop_open_keeps_its_extra_row() {
        let event = shop_open_event(9, 11, 4);
        assert_eq!(
            keys(&event),
            BTreeSet::from(["event", "guid", "content_key", "item_count"])
        );
        assert_eq!(event["event"], "shop_open");
        assert_eq!(event["guid"], 9);
        assert_eq!(event["content_key"], 11);
        assert_eq!(event["item_count"], 4);
    }

    /// T836/F843: a refused 26/8 or 26/10 row names its cause. The old `selection_rejected`
    /// constant hid whether the click was far, stale or unoffered; no two causes may collapse.
    #[test]
    fn refusal_reasons_name_every_npc_error() {
        use npc_interaction::NpcInteractionError;
        let reasons = [
            (NpcInteractionError::UnknownNpc, "unknown_npc"),
            (NpcInteractionError::OutOfRange, "out_of_range"),
            (NpcInteractionError::WrongZone, "wrong_zone"),
            (NpcInteractionError::MissingPosition, "missing_position"),
            (NpcInteractionError::NoInteraction, "no_interaction"),
            (NpcInteractionError::NoOpenShop, "no_open_shop"),
            (NpcInteractionError::InvalidOption, "invalid_option"),
            (NpcInteractionError::WrongMerchant, "wrong_merchant"),
            (NpcInteractionError::InvalidPacket, "invalid_packet"),
            (
                NpcInteractionError::NeedsQuestEngine,
                "quest_engine_unavailable",
            ),
            (
                NpcInteractionError::CoinShop(io::ErrorKind::Other),
                "coin_shop_error",
            ),
        ];
        for (error, expected) in &reasons {
            assert_eq!(refusal_reason(error), *expected);
        }
        let names: BTreeSet<&str> = reasons
            .iter()
            .map(|(error, _)| refusal_reason(error))
            .collect();
        assert_eq!(names.len(), reasons.len(), "two refusals share a reason");
    }

    /// T318: a display row the client entry reader cannot instantiate makes the 49/1
    /// builder refuse instead of sending a partial card. Content cannot author display
    /// rows yet, so this synthetic engine is the only reachable construction of the
    /// failure; the builder is pure, so a refusal changes nothing.
    #[test]
    fn a_malformed_reward_row_is_refused_by_the_offer_builder() {
        use crate::{
            quest_engine::{CharacterEligibility, QuestDefinition, QuestEngine, QuestRequirements},
            rewards::{RewardBundleRow, RewardDisplay, RewardGrant},
        };
        use std::collections::BTreeMap;

        let definition = |row_type: u32| QuestDefinition {
            id: 7,
            title: "Quest 7".into(),
            description: String::new(),
            giver_npc_id: 11,
            turnin_npc_id: 11,
            prerequisite_quest_ids: Vec::new(),
            requirements: QuestRequirements::default(),
            ordered: false,
            objectives: Vec::new(),
            reward: RewardGrant {
                coins: 5,
                items: Vec::new(),
                job_xp: BTreeMap::new(),
                sc: 0,
                display: RewardDisplay {
                    source_guid: 11,
                    player_guid: 3,
                    reward_kind: 0,
                    icon_id: 0,
                    name_id: 0,
                    rows: vec![RewardBundleRow {
                        type_id: row_type,
                        body: vec![0; 34],
                    }],
                },
            },
        };
        let engine = |row_type| {
            QuestEngine::new(
                3,
                vec![definition(row_type)],
                CharacterEligibility::default(),
                None,
            )
            .expect("display rows are not validated at engine construction")
        };

        let offered = quest_offer_packet_with(&engine(3), 7, None).expect("entry type 3 is read");
        let decoded = crate::npc_interaction::decode_quest_offer_49_1(&offered)
            .expect("the populated offer decodes");
        let body = decoded.reward_bundle_body;
        assert_eq!(
            body.len(),
            69 + 4 + 34,
            "a populated reward appends its counted rows"
        );
        assert_eq!(
            i32::from_le_bytes(body[61..65].try_into().unwrap()),
            1,
            "the client loops over exactly one row"
        );
        assert_eq!(u32::from_le_bytes(body[65..69].try_into().unwrap()), 3);
        assert_eq!(&body[69..103], &[0; 34]);
        assert_eq!(i32::from_le_bytes(body[103..107].try_into().unwrap()), 0);

        assert_eq!(
            quest_offer_packet_with(&engine(2), 7, None).unwrap_err(),
            npc_interaction::NpcInteractionError::InvalidPacket
        );
    }
}
