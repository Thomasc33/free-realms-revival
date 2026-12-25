//! The shared fields' tick: one simulation writer per field instance, for every player in it.
use super::*;

type Fault = Box<dyn std::error::Error>;

/// One staged frame of a field: nothing in it is installed, saved or sent yet.
#[derive(Default)]
struct Frame {
    staged: BTreeMap<SessionKey, Box<Gateway>>,
    changed: BTreeSet<SessionKey>,
    private: BTreeMap<SessionKey, Vec<Vec<u8>>>,
    packets: Vec<Vec<u8>>,
    heals: Vec<(u64, u32, osfr_tools::encounter::GroupHeal)>,
    resync: bool,
}

#[cfg(test)]
thread_local! {
    /// Test-only: these characters' own part of the frame panics, standing in for any rule bug.
    pub(super) static PANIC_IN_FRAME: std::cell::RefCell<BTreeSet<u64>> = Default::default();
    /// How often that happened.
    pub(super) static FRAME_PANICS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The same for the part that builds these characters' own view.
    pub(super) static PANIC_IN_VIEW: std::cell::RefCell<BTreeSet<u64>> = Default::default();
}

impl Server {
    /// An error or panic in one player's own part of the frame ends that player's session; the
    /// field goes on for the others. When it is the field's own (or every player's, which cannot be
    /// told from it), the field is frozen; the server and every other field keep running. A frozen
    /// field is tried once more whenever the players ready in it change, because then one player
    /// may turn out to be the cause, or be gone. Once it is empty it starts anew.
    ///
    /// Dormant by default: a field nobody is in (at any readiness) ticks once more, which drops
    /// departed casters' DoTs and expired kill credits, then sleeps until someone enters. Its
    /// clocks are absolute and motion clamps the first elapsed step, so waking needs no catch-up.
    pub(super) fn tick_shared_fields(&mut self, now_ms: u64) {
        let instances = self.membership.field_instances();
        self.dormant_fields
            .retain(|instance| instances.contains(instance));
        for instance in instances {
            let occupied = self.sessions.values().any(|session| {
                self.membership
                    .player_location(session.character_guid)
                    .is_some_and(|l| l.instance_id == instance)
            });
            if let Some(blamed) = self.membership.frozen_field(instance) {
                if !occupied {
                    self.membership.restart_field(instance);
                    // Asleep until someone enters: a field that faults again must not spin here.
                    self.dormant_fields.insert(instance);
                    continue;
                }
                let changed = *blamed != self.ready_in(instance);
                self.membership.take_field_packets(instance);
                if !changed {
                    continue;
                }
                self.membership.thaw_field(instance);
                self.forget_field_actors(instance);
            }
            if occupied {
                self.dormant_fields.remove(&instance);
            } else if !self.dormant_fields.insert(instance) {
                // Already settled; drop stale deltas so a later arrival never replays them.
                self.membership.take_field_packets(instance);
                continue;
            }
            if let Err(error) = contain(|| self.tick_shared_instance(instance, now_ms)) {
                self.membership.freeze_field(instance, self.ready_in(instance));
                event(
                    json!({"event":"field_faulted","instance":instance,"reason":error.to_string()}),
                );
            }
        }
        // (T507) One ambient window per tick, shared by every instance's viewers.
        self.npc_ambient_ms = now_ms;
    }

    /// Take a field's own actors off every screen in it; the next view sends them as they are now.
    /// What happened as the field froze (a death, a wound, a step) was shown to nobody or to some.
    /// Townsfolk, players and what a player does with them are not touched.
    fn forget_field_actors(&mut self, instance: i32) {
        let Some(field) = self.membership.field(instance) else { return };
        let actors = field.actors();
        for session in self.sessions.values_mut() {
            let at = self.membership.player_location(session.character_guid);
            if at.is_none_or(|l| l.instance_id != instance) {
                continue;
            }
            let shown = session.known_npcs.intersection(&actors).copied().collect();
            let (_, removals) = NpcVisibility::hidden_view(&shown);
            let sent = removals
                .iter()
                .try_for_each(|packet| session.queue_shared_message(&wrap_application(packet)));
            if let Err(error) = sent {
                Self::refuse_field_delivery(session, error);
            }
            session.known_npcs.retain(|guid| !shown.contains(guid));
            session.npc_view_position = None; // its view is built again
        }
    }

    /// The sessions that take part in this field's tick: placed, ready and in a loaded world.
    fn ready_in(&self, instance: i32) -> BTreeSet<SessionId> {
        let ready = self.sessions.values().filter(|session| {
            let at = self.membership.player_location(session.character_guid);
            field_recipient_matches(
                session.gateway.is_world_loaded(),
                at.map(|l| (l.instance_id, l.ready)),
                instance,
            )
        });
        ready.map(|session| session.id).collect()
    }

    pub(super) fn tick_shared_instance(
        &mut self,
        instance: i32,
        now_ms: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(mut field) = self.membership.field(instance).cloned() else {
            return Ok(());
        };
        let mut active = Vec::new();
        let mut quests = BTreeSet::new();
        for (key, session) in &self.sessions {
            if self
                .membership
                .player_location(session.character_guid)
                .is_some_and(|l| l.instance_id == instance && l.ready)
                && session.gateway.is_world_loaded()
            {
                if let Some(player) = session.gateway.field_participant() {
                    if let Some(game) = session.gateway.gameplay() {
                        quests.extend(game.active_field_quests());
                    }
                    active.push((*key, player));
                }
            }
        }
        field.retain_casters(&active.iter().map(|(_, p)| p.guid).collect(), now_ms);
        field.set_active_quests(&quests, &world_event_routing::running_events(&self.world, instance));
        // (R) Current poses/caps first. Hold only already-known corpses through
        // lethal HP delivery, then remove once. New observers get current HP,
        // never a replay of action deltas committed before their AddNpc.
        let previous: BTreeMap<_, _> = self
            .sessions
            .values()
            .map(|s| (s.id, s.known_npcs.clone()))
            .collect();
        self.sync_field_views(instance, &field, true, now_ms)?;
        for (key, player) in &mut active {
            player.known_npcs = Some(self.sessions[key].known_npcs.clone());
        }
        let committed = self.membership.take_field_packets(instance);
        // (R) Only a lethal committed HP update needs the held corpse removed.
        // Idle ticks already reconciled poses/readiness above; do not rank the
        // entire passive population twice when simulation changes nothing.
        let mut resync = committed.iter().any(|packet| {
            // 35/5: the actor, percent, max, current (`encounter::wire::enemy_hp`).
            packet.starts_with(&[35, 0, 5, 0])
                && packet.get(20..24) == Some(0_u32.to_le_bytes().as_slice())
        });
        let deliveries = self
            .sessions
            .values()
            .flat_map(|recipient| {
                let retained = recipient
                    .known_npcs
                    .intersection(&previous[&recipient.id])
                    .copied()
                    .collect();
                field_packets_for(
                    recipient,
                    &self.membership,
                    &self.world.players,
                    instance,
                    &committed,
                    &retained,
                )
            })
            .collect::<Vec<_>>();
        self.queue_field_deliveries(deliveries);
        let Some(elapsed) = field.due(now_ms) else {
            self.membership.install_field(instance, field.clone());
            if resync {
                self.sync_field_views(instance, &field, false, now_ms)?;
            }
            return Ok(());
        };
        // A frame that one player's part breaks is computed again without that player, from the
        // same start; if it breaks for every one of them, the field is at fault (`fail_players`).
        let (start, players) = (field.clone(), active.len());
        let mut failed = Vec::new();
        let frame = loop {
            match self.field_frame(&active, &mut field, now_ms, elapsed) {
                Ok(frame) => break frame,
                Err((Some(key), error)) if failed.len() + 1 < players => {
                    active.retain(|(other, _)| *other != key);
                    failed.push((key, error));
                    field = start.clone();
                }
                Err((_, error)) => return Err(error),
            }
        };
        self.fail_players(instance, failed, players)?;
        let Frame { mut staged, changed, mut private, packets, mut heals, resync: moved } = frame;
        resync |= moved;
        // NPC/resource changes and packets publish only after affected saves. A player whose save
        // fails keeps the state on disk, gets nothing of this tick and leaves; the field goes on.
        for key in &changed {
            let Some(session) = self.sessions.get_mut(key) else { continue };
            if let Err(error) = save(&session.state_path, &staged[key].snapshot()) {
                session.fail(error);
                staged.remove(key);
                private.remove(key);
                heals.retain(|(caster, ..)| *caster != session.character_guid);
            }
        }
        for (key, gateway) in staged {
            self.sessions.get_mut(&key).unwrap().gateway = gateway;
        }
        self.membership.install_field(instance, field.clone());
        for (key, replies) in private {
            let Some(session) = self.sessions.get_mut(&key) else {
                continue;
            };
            for reply in replies {
                if let Err(error) = session.queue_shared_message(&wrap_application(&reply)) {
                    Self::refuse_field_delivery(session, error);
                    break;
                }
            }
        }
        let deliveries = self
            .sessions
            .values()
            .flat_map(|recipient| {
                field_packets_for(
                    recipient,
                    &self.membership,
                    &self.world.players,
                    instance,
                    &packets,
                    &recipient.known_npcs,
                )
            })
            .collect::<Vec<_>>();
        self.queue_field_deliveries(deliveries);
        if resync {
            self.sync_field_views(instance, &field, false, now_ms)?;
        }
        // Relay only after the tick commits, so staged gateways cannot overwrite a heal.
        for (caster, zone, heal) in heals {
            self.world.heal_group(caster, zone, heal, &mut self.membership, &mut self.sessions);
        }
        Ok(())
    }

    /// Every player's effects, the enemies' motion and what it did to each player, on clones.
    /// An error names the player whose own part broke, or nobody when it was the field's.
    fn field_frame(
        &self,
        active: &[(SessionKey, osfr_tools::encounter::FieldParticipant)],
        field: &mut osfr_tools::encounter::SharedFieldState,
        now_ms: u64,
        elapsed: u64,
    ) -> Result<Frame, (Option<SessionKey>, Fault)> {
        let mut frame = Frame::default();
        for (key, player) in active {
            let mut gateway = self.sessions[key].gateway.clone();
            let out = contain(|| {
                #[cfg(test)]
                if PANIC_IN_FRAME.with_borrow(|broken| broken.contains(&player.guid)) {
                    FRAME_PANICS.set(FRAME_PANICS.get() + 1);
                    panic!("test");
                }
                Ok(gateway.tick_shared_effects(field, now_ms)?)
            })
            .map_err(|error| (Some(*key), error))?;
            if let Some(heal) = out.group_heal {
                frame.heals.push((player.guid, gateway.state().zone_id, heal));
            }
            frame.resync |= out.changed;
            if out.changed {
                frame.changed.insert(*key);
            }
            for reply in out.replies {
                if field_packet(&reply) {
                    frame.packets.push(reply);
                } else {
                    frame.private.entry(*key).or_default().push(reply);
                }
            }
            frame.staged.insert(*key, gateway);
        }
        let Some((driver, _)) = active.first() else { return Ok(frame) };
        let players = active.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>();
        // One step for everybody on the first player's engine: a fault here always blames the field.
        let motion = frame.staged.get_mut(driver).unwrap();
        let (out, hits) = contain(|| Ok(motion.tick_shared_motion(field, &players, now_ms, elapsed)?))
            .map_err(|error| (None, error))?;
        frame.resync |= out.changed;
        frame.packets.extend(out.replies.into_iter().filter(|p| field_packet(p) || p.starts_with(&[15, 0, 1, 0])));
        for (key, player) in active {
            let damage = hits
                .iter()
                .filter(|(guid, _)| *guid == player.guid)
                .map(|(_, damage)| *damage)
                .fold(0_u32, u32::saturating_add);
            let engaged = field.enemies_targeting(player.guid);
            let gateway = frame.staged.get_mut(key).unwrap();
            // Evaluate the personal escort against this frame's canonical enemies,
            // after the owner has taken damage. Neither actor nor progress is shared.
            let (damage, escort) = contain(|| {
                Ok((
                    gateway.receive_field_damage(damage, now_ms, engaged)?,
                    gateway.tick_harley_shared(field, now_ms)?,
                ))
            })
            .map_err(|error| (Some(*key), error))?;
            if damage.changed || escort.changed {
                frame.changed.insert(*key);
            }
            let replies = frame.private.entry(*key).or_default();
            replies.extend(damage.replies);
            replies.extend(escort.replies);
        }
        Ok(frame)
    }

    pub(super) fn sync_field_views(
        &mut self,
        instance: i32,
        field: &osfr_tools::encounter::SharedFieldState,
        hold_deaths: bool,
        now_ms: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let candidates = field.interest_candidates(hold_deaths);
        let Some(row) = self.membership.instance(instance) else {
            return Ok(());
        };
        let zone = ZoneInstance::from_world(row.zone_id, instance)?;
        // Reuse W96's grid for candidates, never the capped PC observer sets.
        let nearby: BTreeSet<_> = candidates
            .iter()
            .flat_map(|npc| self.world.players.nearby_sessions(zone, npc.position))
            .collect();
        let ambient_from = self.npc_ambient_ms;
        let ambient_world = (&self.world.players, &self.membership, zone, instance);
        let (mut viewers, mut failed) = (0, Vec::new());
        for (key, session) in self.sessions.iter_mut() {
            let Some((location_instance, ready)) = self
                .membership
                .player_location(session.character_guid)
                .map(|l| (l.instance_id, l.ready))
            else {
                continue;
            };
            if location_instance != instance {
                continue;
            }
            // Same tested predicate as field delivery: readiness and a loaded
            // world must both hold before this viewer may keep actors.
            let valid = field_recipient_matches(
                session.gateway.is_world_loaded(),
                Some((location_instance, ready)),
                instance,
            );
            viewers += usize::from(valid);
            // This viewer's own part: whatever breaks in it is theirs. An actor's first packets are the
            // same for every viewer, so those blame the field: it would break for each newcomer.
            let mut field_fault = None;
            let viewed = contain(|| {
                // (T507) Ambient before the unchanged-view skip so idle NPCs animate
                // every tick. `hold_deaths` marks the first pass of this instance;
                // later resync passes in the same tick must not repeat the window.
                if valid && hold_deaths {
                    ambient::queue_due(session, ambient_world, ambient_from, now_ms);
                }
                let fields: Vec<_> = candidates
                    .iter()
                    .copied()
                    .filter(|npc| {
                        nearby.contains(&session.id)
                            && (field.health(npc.guid) != Some(0)
                                || session.known_npcs.contains(&npc.guid))
                    })
                    .collect();
                let revision = session
                    .gateway
                    .gameplay()
                    .map_or(0, |game| game.npc_visibility_revision());
                let quest_revision = session
                    .gateway
                    .gameplay()
                    .map_or(0, |game| game.quest_marker_revision());
                if valid
                    && session.npc_visibility_revision == Some(revision)
                    && session.quest_marker_revision == quest_revision
                    && session.npc_view_position == Some(session.gateway.state().position)
                    && session.npc_view_fields == fields
                {
                    return Ok(());
                }
                let zone_id = session.gateway.state().zone_id;
                let renewed = (
                    session.npc_visibility_revision != Some(revision),
                    session.quest_marker_revision != quest_revision,
                );
                let (wanted, added, mut outgoing) =
                    build_view(session, valid, &fields, &session.known_npcs, renewed)?;
                for &guid in &added {
                    if !session.known_npcs.contains(&guid) {
                        match contain(|| Ok(field.initialization(guid)?)) {
                            Ok(packets) => outgoing.extend(packets),
                            Err(error) => {
                                field_fault = Some(error);
                                return Ok(());
                            }
                        }
                    }
                }
                if let Err(error) = outgoing
                    .iter()
                    .try_for_each(|reply| session.queue_shared_message(&wrap_application(reply)))
                {
                    Self::refuse_field_delivery(session, error);
                    return Ok(());
                }
                if !added.is_empty() || wanted.len() != session.known_npcs.len() {
                    let table = session.gateway.gameplay().and_then(Gameplay::npc_table);
                    session.passive_draws.commit(table, zone_id, &wanted, &added);
                }
                session.npc_visibility_revision = Some(revision);
                session.quest_marker_revision = quest_revision;
                session.known_npcs = wanted;
                session.npc_view_position = valid.then_some(session.gateway.state().position);
                session.npc_view_fields = fields;
                Ok(())
            });
            if let Some(error) = field_fault {
                return Err(error);
            }
            if let Err(error) = viewed {
                failed.push((*key, error));
            }
        }
        // Most views do not change, and one that is not built proves nothing. So before a player is
        // blamed, the others' views are built whole; when none can be, it is the field's fault.
        if !failed.is_empty() && failed.len() < viewers {
            let healthy = self.sessions.iter().any(|(key, session)| {
                let at = self.membership.player_location(session.character_guid);
                let loaded = session.gateway.is_world_loaded();
                field_recipient_matches(loaded, at.map(|l| (l.instance_id, l.ready)), instance)
                    && failed.iter().all(|(other, _)| other != key)
                    && contain(|| {
                        let mut fields = candidates.clone();
                        fields.retain(|npc| field.health(npc.guid) != Some(0));
                        build_view(session, true, &fields, &BTreeSet::new(), (true, true))
                    })
                    .is_ok()
            });
            if !healthy {
                return Err(failed.swap_remove(0).1);
            }
        }
        self.fail_players(instance, failed, viewers)
    }

    /// End the sessions of the players whose own part of a field broke. When it broke for every one
    /// of the `players`, it is the field's fault: nobody is sent away.
    fn fail_players(
        &mut self,
        instance: i32,
        failed: Vec<(SessionKey, Fault)>,
        players: usize,
    ) -> Result<(), Fault> {
        if failed.len() >= players.max(1) {
            return Err(failed.into_iter().next().unwrap().1);
        }
        for (key, error) in failed {
            if let Some(session) = self.sessions.get_mut(&key) {
                event(json!({
                    "event":"field_player_removed","guid":session.character_guid,
                    "character":save_failure::name_of(session),"instance":instance,
                    "reason":save_failure::without_path(&error.to_string())
                }));
                session.fail(save_failure::keepable(error));
            }
        }
        Ok(())
    }
}

/// Whether the player's field is frozen. Then nobody may hit its enemies, which cannot hit back, or
/// start a battle in it; the player gets the client's own cast failure (an item press gets it from
/// the caller) and is told once.
pub(super) fn answer_frozen(
    membership: &mut World,
    (guid, zone): (u64, u32),
    action: &osfr_tools::encounter::SharedFieldAction,
    outcome: &mut GatewayOutcome,
) -> bool {
    let instance = membership.field_for_player(guid, zone).map(|(instance, _)| instance);
    let Some(tell) = instance.and_then(|instance| membership.tell_frozen(instance, guid)) else {
        return false;
    };
    if matches!(action, osfr_tools::encounter::SharedFieldAction::Ability { .. }) {
        outcome.replies.push(wrap_application(&osfr_tools::abilities::unsupported_cast_failure()));
    }
    if tell {
        let line = "This area has stopped for a moment. You can leave it by the map.";
        outcome.replies.push(wrap_application(&osfr_tools::chat::system(line)));
    }
    true
}

/// What a viewer who has the `known` actors should have, what of it is new, and the packets for
/// both, all but the field actors' first ones. `renewed`: the passive actors, the quest markers.
fn build_view(
    session: &Session,
    valid: bool,
    fields: &[osfr_tools::world::NpcInterest],
    known: &BTreeSet<u64>,
    renewed: (bool, bool),
) -> Result<(BTreeSet<u64>, Vec<u64>, Vec<Vec<u8>>), Fault> {
    // A session that loses readiness or its loaded world remains in this
    // instance until re-entry. Remove actors it still knows through the
    // original 35/3 path (client dispatcher 0x00930714, reader 0x008d69f0).
    // Sessions in another instance keep their own view and are reconciled
    // by that instance.
    let game = session.gateway.gameplay().filter(|_| valid);
    let state = session.gateway.state();
    #[cfg(test)]
    PANIC_IN_VIEW.with_borrow(|broken| assert!(!broken.contains(&state.guid)));
    let (known, mut outgoing) = match game.and_then(Gameplay::npc_table) {
        Some(table) if renewed.0 => session.passive_draws.reconcile(table, state.zone_id, known),
        _ => (std::borrow::Cow::Borrowed(known), Vec::new()),
    };
    let (wanted, packets) = match game {
        Some(game) => game.shared_npc_view(state, fields, &known)?,
        None => NpcVisibility::hidden_view(&known),
    };
    outgoing.extend(packets);
    if let Some(game) = game.filter(|_| renewed.1) {
        let kept = known.intersection(&wanted).copied().collect();
        outgoing.extend(game.quest_marker_packets(&kept));
    }
    let added = wanted.difference(&known).copied().collect();
    Ok((wanted, added, outgoing))
}
