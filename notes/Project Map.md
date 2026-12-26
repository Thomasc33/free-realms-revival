# Project Map

Generated from the code at `d89f8eaca` by `scripts/project_map.py`; rerun it after a merge instead of editing by hand.
System status (what works in the client) is not here: it lives in the per-game checklist sheets and native runs.

Columns: module, lines, used by the gateway/gameplay hub/a binary, test files naming it, purpose (its first doc line).

## src (crate root)

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `abilities.rs` | 1007 | yes | 55 | Small, data-driven ability resolver. |
| `account.rs` | 519 | yes | 48 | Account ownership and pre-game character request handlers. |
| `account_store.rs` | 1145 | yes | 94 | Versioned account/character JSON storage. |
| `activity_portal.rs` | 1030 | yes | 19 | W150: the activity portal list (167/1/1), its refresh (167/1/4) and the Play choice (167/1/2). |
| `area_banner.rs` | 126 |  | 1 | T900: the area-enter banner. |
| `areas.rs` | 344 | yes | 16 | Areas from content: places of their own that a player walks into through a door. |
| `artifact_hunt.rs` | 174 | yes | 6 | Artifact Hunt, on the shared Type8 engine. |
| `base_ui.rs` | 76 |  | 3 | L952: BaseUi (opcode 47) packets the server sends to the client's UI. |
| `board_goals.rs` | 44 |  | 0 | The Goals panel of the two board games, checkers and chess: which of the offer's goals a turn moved, and how the last ones stand when the game is over. |
| `boombox.rs` | 3396 | yes | 11 | The boombox catalogue (`boomboxes.json`, T459), one row per client boombox item, and the boxes pressed from the item bar (T461): a [`Boomboxes`] set of live box |
| `bundle_budget.rs` | 61 | yes | 0 | (R) Outbound application-reply budget for one client message (F179). |
| `card_face.rs` | 52 |  | 0 | The small round portraits at the card table. |
| `card_game.rs` | 1515 | yes | 13 | T504: the card-game activity rows (Trading Card Game, category 11, and Treasure War, category 26) the activity portal publishes, loaded from `data/content/card_ |
| `card_match.rs` | 964 |  | 0 | Card matches between two players: who sits where, the clocks, lost lines and giving up. |
| `card_rules.rs` | 16 |  | 0 | The card game's rules engine. |
| `card_service.rs` | 1404 |  | 4 | T763: the Card Duelist (TCG) service wire, decoded from `tcg/FreeRealmsTCG.dll` (lab/content/tcg/analysis/lead-login-decode-2026-10-26.md): the compact integer  |
| `character_store.rs` | 224 | yes | 188 | One local character snapshot. |
| `chat.rs` | 262 | yes | 152 | The original client's chat request and system-message wire shapes. |
| `checkers.rs` | 1277 | yes | 7 | L104: checkers rules and movie text for client minigame type 7 (MiniGameData 21, the live Games window row 514), played against the server. |
| `checkers_lobby.rs` | 308 |  | 0 | A lobby game of checkers: the one board two clients share. |
| `chess.rs` | 2356 |  | 20 | Chess table service for client minigame type 6. |
| `chess_engine.rs` | 368 |  | 0 | L105: an optional UCI chess engine (the official, unmodified Stockfish binary) for the computer side of a chess table. |
| `chess_service.rs` | 887 | yes | 5 | Chess routing through the shared minigame lifecycle. |
| `client_areas.rs` | 416 | yes | 12 | T457: opcode 89 `PacketSetClientArea`, the server's switch for the client areas that FabledRealmsAreas.xml ships with `AreaEnabled="0"`: always-on areas, month/ |
| `coin_shop.rs` | 2561 | yes | 25 | Coin Shop purchases and the Station Cash Marketplace handshake. |
| `collection_catalogue.rs` | 500 |  | 10 | Collection catalogue taken from our own login capture (T447). |
| `collection_coins.rs` | 478 |  | 9 | Which collection entry each placed exploration coin ticks (T449) and the live authoring overlay (T525). |
| `combat.rs` | 440 | yes | 111 | A deliberately small, original sandbox encounter using verified NPC framing. |
| `consumable_effects.rs` | 756 | yes | 15 | T473: the per-player timed effect stack behind treats, cakes and transformations. |
| `content.rs` | 1882 | yes | 485 | Versioned offline content records. |
| `content_cache.rs` | 192 | yes | 0 | Parsed content that logins share. |
| `cooking.rs` | 1278 | yes | 65 | Original Cooking GFx protocol with reconstructed phase tuning. |
| `daily_wheel.rs` | 872 | yes | 1 | The daily wheels ("Spin For The Win!"): offer the spins, open the movie, answer the movie's messages, draw and pay the prize, and keep each character's spins. |
| `derby.rs` | 3923 |  | 36 | Native Demo Derby packets and a bounded server-authoritative bout candidate. |
| `derby_gateway.rs` | 1266 | yes | 12 | Optional ordinary-entry binding for the native demolition derby. |
| `dev_teleport.rs` | 828 | yes | 7 | Developer-only `realm goto` relocation to a named actor in the world zone. |
| `embedded.rs` | 11 |  | 27 | The servers and the headless client as library calls, for the mobile client (`mobile/net`): iOS starts no other programs. |
| `encounter.rs` | 1975 | yes | 156 | Local opening encounters over community-documented native packets. |
| `encounter_invite.rs` | 294 |  | 4 | T440 (Shared World slice 5): the ordinary group-encounter invitation. |
| `endless_effects.rs` | 94 |  | 0 | Effects the client never ends by itself: they have a particle part that goes on for ever and no lifetime of their own. |
| `enemies.rs` | 854 |  | 109 | Instance-scoped enemies. |
| `event_calendar.rs` | 791 |  | 15 | The event calendar: which events exist, what each brings, and when each runs. |
| `fishing.rs` | 920 |  | 24 | Free Realms fishing (`BaseFishingPacket`, opcode 138): wire codec and session tracker. |
| `fishing_service.rs` | 2205 | yes | 8 | Server-authoritative fishing service for native minigame type 21. |
| `forging.rs` | 1780 | yes | 27 | Forging139 drives the original match-three movie with a server-owned board. |
| `fotomat.rs` | 270 | yes | 3 | Fotomat portraits: the client's 156/2 `PacketPortraitDataRequest` and the 156/3 `PacketPlayerImageData` reply, plus the quiet 115 portrait CRC. |
| `game_clock.rs` | 209 | yes | 2 | T469: the game clock in the opcode 52 time-sync reply, so the client's sky runs. |
| `game_room.rs` | 548 | yes | 2 | The game lobby's rooms: who opened the list, who sits in which game, and when it starts. |
| `game_rules.rs` | 323 | yes | 16 | Account membership and local game-rule policy. |
| `game_store.rs` | 342 | yes | 68 | Version-seven character, gameplay, housing, pet and recipe snapshots, committed together. |
| `gameplay.rs` | 4776 | yes | 315 | Local gameplay integration. |
| `gateway.rs` | 2092 | yes | 256 | Per-character application gateway backed by a private, verified reference. |
| `gm_panel.rs` | 238 |  | 1 | L072: the referee (GM) panel's chat protocol, for the client mod from Sanctuary PR #163. |
| `group_play.rs` | 129 |  | 0 | PB2 group play: the tunable values of shared credit and the job a group row shows. |
| `guilds.rs` | 2352 | yes | 12 | World-server guild state and family-129 request decoding. |
| `harvest_nodes.rs` | 1443 | yes | 27 | Harvest-node content imported from the pinned Legacy data tables and the community collection tables (T523), and (W171) the ordinary way into mining and harvest |
| `harvesting.rs` | 1365 | yes | 49 | Harvesting (original MatchThree "Farming" movie, MiniGameData type 8). |
| `harvesting_lifecycle.rs` | 538 |  | 0 | Harvesting adapter for the shared minigame run lifecycle. |
| `hash.rs` | 37 |  | 48 | One SplitMix64 mixer for every seeded stream. |
| `hosted_table.rs` | 129 | yes | 3 | A running lobby game's table as the World holds it: a seat's message borrows it for its own transaction, and it comes back after the commit (`bin/osfr_gateway/r |
| `housing.rs` | 1642 | yes | 38 | Housing / property / furniture placement state for one restored server. |
| `housing_native.rs` | 1346 |  | 8 | Native housing placement codecs. |
| `housing_rating.rs` | 426 |  | 1 | Housing directory wire format. |
| `housing_service.rs` | 3113 | yes | 8 | Housing integration service: the callable seam between the recovered native housing requests, the restored `housing` state machine and the live character `Inven |
| `identity.rs` | 566 | yes | 83 | One native-created local character. |
| `inventory.rs` | 2573 | yes | 256 | Typed local inventory state and evidenced inventory packet shapes. |
| `inventory_item_table.rs` | 189 |  | 0 | T877: the release item table, `item-table.json` beside `inventory.json`. |
| `inventory_missing_models.rs` | 54 |  | 0 | Clothes whose model file the game never had for one of the four bodies: not in the client's packs and not on the asset host (asked 2026-12-24). |
| `inventory_stand_ins.rs` | 196 |  | 0 | Clothes of a pack with a model of their own, sent to a player whose client has not got the pack. |
| `inventory_v2_fixes.rs` | 126 |  | 6 | Narrow inventory wire fixes and a fail-closed startup catalogue encoder. |
| `inventory_waiting.rs` | 56 |  | 0 | The weapon of a job whose own weapon waits in the save: one of a mod that is off, or of a newer release that another device of the player has, or one that this  |
| `item_bar.rs` | 1320 | yes | 17 | W146/T510: the four-slot item bar and the data-driven consumable rows (potions, food auras, transformation treats and size effects). |
| `item_categories.rs` | 135 | yes | 2 | Item category reference data, using the community 44/2 wire description. |
| `job_browser.rs` | 167 |  | 4 | The Jobs window's Become-a list: the 147/1 `ActivityProfileList` the client fills its `ActivityFinderDataSource` from, so `JobBrowser:StartJobQuest` (`ScriptsBa |
| `jump_relay.rs` | 254 | yes | 1 | Decode and relay the native client's separate jump update (opcode 164). |
| `kart_ai.rs` | 1502 |  | 3 | C6: server-driven AI racers for the kart race (`data/content/kart_ai.json`). |
| `kart_entry.rs` | 774 |  | 17 | Native kart race-entry handler: the tunneled inner-opcode-33 register exchange. |
| `kart_gateway.rs` | 1472 | yes | 12 | Optional race entry binding. |
| `kart_lobby_native.rs` | 601 | yes | 3 | Native kart lobby definition codec: opcode 102 sub 2. |
| `kart_pickups.rs` | 764 |  | 3 | Kart pickup set: native `33/15` create, `33/16` destroy and `33/18` grant, plus the bounded positional authority a caller runs *after* its own claim validation. |
| `kart_progress_native.rs` | 298 |  | 5 | Native kart progress payload codecs for the vehicle-race family (inner opcode 33). |
| `kart_racing.rs` | 732 |  | 9 | Kart Racing (original lobby game type 1) bounded session contract. |
| `kart_rewards.rs` | 354 |  | 2 | Kart reward registration and the one-shot payout seam for one finished race. |
| `kart_rows.rs` | 208 |  | 8 | L930: the MiniGameData rows the kart race serves (`kart_rows.json`, beside `kart_gates.json`). |
| `kart_service.rs` | 2926 | yes | 8 | Kart race service: server-side lifecycle, control, gate validation and finish. |
| `kart_tracks.rs` | 113 |  | 4 | P-kart-racing: one race package per track scene beyond the frozen Wildwood one (`data/content/kart_tracks/<scene>.json`, built from the client's own gate curtai |
| `kart_weapons.rs` | 1376 |  | 1 | Kart weapon packet codecs and a bounded local visual lifecycle. |
| `le.rs` | 42 | yes | 1 | Little-endian field reads that cannot panic (L109, hygiene pass). |
| `lib.rs` | 214 |  | 76 |  |
| `linked_identity.rs` | 511 | yes | 0 | (R) The optional shared ID (`identity/DESIGN.md`): checks the issuer's signed statement in an AUTH2 login and keeps which account it belongs to. |
| `lobby_wire.rs` | 369 |  | 1 | Family 101: the game lobby's packets, as the client reads them (`HandleLobbyPacket` `00923210`, header `008d90b0`: `i16 101, i8 sub`). |
| `login.rs` | 975 | yes | 168 | Minimal loopback external-login protocol (LoginUdp_6). |
| `login_auth.rs` | 521 | yes | 7 | (R) Launcher key-pair authentication, not recovered Free Realms protocol. |
| `loot_tables.rs` | 354 |  | 1 | L084 (Sanctuary port P3): keyed loot tables of weighted entries. |
| `mail_sorting.rs` | 65 | yes | 5 | L103: Mail Sorting, the Postman's minigame, on the shared Type8 engine. |
| `main.rs` | 307 |  | 34 |  |
| `matchmaking.rs` | 1659 |  | 3 | Reconstructed transport-free queue and match coordination. |
| `minigame.rs` | 1723 | yes | 81 | Shared, persistent lifecycle for one player's active minigame run. |
| `mining.rs` | 3577 | yes | 61 | Mining18 (TYPE8) shared match-three engine for the original `game_mining.gfx` movie. |
| `mining_lifecycle.rs` | 518 |  | 0 | Mining adapter for the shared minigame run lifecycle. |
| `moderation.rs` | 320 | yes | 4 | L042 staff moderation: mute, kick and ban, stored per account in the account store as unix seconds (ids only, never names). |
| `mods.rs` | 1082 | yes | 5 | World mods: small folders of JSON changes a host lays over the world content. |
| `mounts.rs` | 1821 | yes | 22 | Session-scoped mount ownership and actor lifecycle. |
| `movement.rs` | 504 | yes | 61 | Transport-free validation for client-reported player positions. |
| `music_game.rs` | 1123 | yes | 4 | L123: "Feeling the Beat!", client minigame type 9 (MiniGameData 201-205; the Games window rows 511-513 and 568 are 201-204, and every song is offered at a music |
| `mystery_chest.rs` | 259 |  | 4 | Mystery Chest protocol codec. |
| `mystery_chest_loot.rs` | 482 | yes | 3 | Local loot bindings; the original drop distribution was not supplied. |
| `name_filter.rs` | 243 | yes | 0 | Words that a new character's name may not have. |
| `nameplate.rs` | 258 |  | 17 | Whose name the client draws over an actor: AddNpc (35/2) `hide_nameplate`, set the way the 2014 servers set it (nameplates piece, lead spec 2026-11-11). |
| `net_policy.rs` | 307 | yes | 1 | Which addresses the servers may listen on and accept packets from (Security Model L1). |
| `npc_ambient.rs` | 566 | yes | 3 | T507/T552: per-model ambient animations for passive content NPCs. |
| `npc_interaction.rs` | 2568 | yes | 86 | Content-backed NPC interaction state for the restoration server. |
| `npc_life.rs` | 393 |  | 4 | F6 (op-P-npc-life): how a passive world actor stands: its idle pose and its floor. |
| `npc_notifications.rs` | 131 |  | 2 | Actor notifications: the 35/10 `PlayerUpdatePacketAddNotifications` packet and the content row behind it (a minimap indicator and an overhead icon for an actor) |
| `npc_presentation.rs` | 327 |  | 6 | T899: what an NPC's name id says about how it looks and answers a hover (`npc_presentation.json`): the hover cursor (35/12), the shop or combat marker rows (35/ |
| `obstacles.rs` | 1281 | yes | 7 | Zone obstacle meshes from the client's placed `CDTA` collision assets (T534). |
| `offer_boosts.rs` | 342 |  | 2 | The Marketplace panel on every minigame offer (P-games-window): which store bundles an offer advertises, and the session's watch over the offer that is open. |
| `opening.rs` | 1028 | yes | 212 | Bounded, persistent opening-story progression from private recovered content. |
| `opening_abilities.rs` | 708 | yes | 11 | Basic native hotbars from private, pinned community metadata. |
| `opening_journal.rs` | 609 | yes | 2 | Native opening quest journal, derived from the preserved client readers. |
| `opening_world.rs` | 148 | yes | 8 | Native actors and interaction menus for the bounded opening content. |
| `pathing.rs` | 590 | yes | 2 | Answer to the client's path request (98/1): the objective breadcrumb and Take Me There. |
| `pet_follow.rs` | 872 |  | 2 | T455: server-owned pet following. |
| `pets.rs` | 4173 | yes | 63 | Saved pet roster and bounded client-shaped pet state. |
| `placed_cakes.rs` | 659 | yes | 4 | T556: placed birthday cakes, part 1 of 2. |
| `placement.rs` | 422 |  | 110 | Authoring checks over the same JSON that Studio edits and the server loads. |
| `player_gm_menu.rs` | 227 |  | 0 | L081 (owner 2026-10-31): the admin-only GM wheel on another player's click wheel. |
| `player_radial.rs` | 509 | yes | 3 | Player radial menu and Inspect (W143, Unrouted Client Requests brief #13). |
| `player_reports.rs` | 650 |  | 1 | Player reports: one player tells the host about another one. |
| `players.rs` | 1147 | yes | 74 | Live player sessions and deterministic area-of-interest message fanout. |
| `portrait_upload.rs` | 375 |  | 2 | L071: the Fotomat portrait upload. |
| `power_ups.rs` | 470 | yes | 17 | Combat power-up drop tables: content schema, bounded loader, pure roll. |
| `profiles.rs` | 1053 | yes | 185 | Native class selection backed by verified private profile payloads. |
| `progression_extras.rs` | 2146 | yes | 19 | Collections, achievements, titles and claim-window state. |
| `quest_dialogue.rs` | 299 | yes | 0 | T543: multi-line quest talk conversations with player responses and retries. |
| `quest_engine.rs` | 5003 | yes | 135 | Definition-driven quest state and protocol sequence candidate. |
| `quest_journal.rs` | 390 | yes | 10 | Quest journal requests from the client: select a tracked quest (47/12), lock the selection (47/13) and start a breadcrumb quest (49/15). |
| `quest_markers.rs` | 194 | yes | 5 | Quest markers: the 35/10 and 35/11 packets and the rule that picks each NPC's marker. |
| `quest_offer_block.rs` | 215 |  | 0 | Why a quest giver cannot offer a quest now: the one gate list `offer_denial` and `accept` read, kept finer than [`QuestDenial`] so an NPC click that offers noth |
| `quest_repeat.rs` | 297 |  | 0 | Repeatable quests and completion counts (owner 2026-11-11: a "Repeatable" checkbox and "every N hours", 24 being daily; fanbyte: Going Batty "is repeatable once |
| `quests.rs` | 714 | yes | 202 | Persistent local quest counters and a reconstructed checkpoint activity. |
| `realm_events.rs` | 734 |  | 0 | Realm events: what keeps the world lively, as data (`realm_events.json`, which only packs bring; without the file nothing here runs and the game is the restored |
| `recipe_book.rs` | 425 | yes | 3 | Recipe-book start (client request 26/24) at a real crafting station, and the recipe window a station interaction opens (server command 26/25, [`open_window`]). |
| `recipes.rs` | 769 | yes | 27 | Crafting recipe content. |
| `redeem_codes.rs` | 484 | yes | 2 | L081: redeem codes (owner 2026-10-31: kept for handing out items, including the realm's own assets later). |
| `rewards.rs` | 442 | yes | 143 | Pure reward transaction staging over the existing inventory and profile snapshots. |
| `road_graph.rs` | 321 | yes | 2 | FabledRealms road graph: the client's own `FabledRealms.map`, for 98/1 path replies. |
| `save_lease.rs` | 264 | yes | 1 | Who may use a world's saves: one gateway, or a program that copies or replaces the folder. |
| `save_moves.rs` | 85 | yes | 0 | The names beside a `state/` folder that everybody who moves or guards it must agree on, as endings of that folder's name, and how its locks are opened. |
| `scene_files.rs` | 401 |  | 0 | What a pack's scene files must look like before a client of 2014 may load them. |
| `secure_channel.rs` | 401 | yes | 1 | The client's secure channel ("s-channel", CSC): the Marketplace preview and order requests (66/1, 66/3) and the Station Cash window's buy (66/43) arrive sealed, |
| `security_log.rs` | 589 | yes | 8 | Bounded security audit (Security Model L9). |
| `server_rules.rs` | 229 | yes | 0 | A host's own rules for one server: cheats, what a new character starts with, and the coin and XP rates. |
| `session.rs` | 110 | yes | 226 | Session/control framing verified against the supplied SOE implementation and pinned Sanctuary Multi/ClockSync handlers. |
| `ship_combat.rs` | 3656 | yes | 4 | L963: the ship combat packet family (Pirate's Plunder), client family 94. |
| `shop_stock.rs` | 303 |  | 2 | B2 (owner 2026-11-11, "everything available"): limited shop stock. |
| `smelting.rs` | 1284 | yes | 26 | Original smelting GFx protocol with explicitly reconstructed phase tuning. |
| `soccer.rs` | 1073 |  | 33 | Soccer packet layouts recovered from the native client readers and writers. |
| `soccer_ball.rs` | 228 |  | 2 | L955: the soccer ball in flight and on the turf: gravity, air drag, bounce and grass friction, stepped in 10 ms substeps. |
| `soccer_bots.rs` | 1042 |  | 3 | L932: the server's soccer players (owner 2026-11-02: "Soccer needs enemy ai"). |
| `soccer_entry.rs` | 1481 | yes | 6 | Native soccer entry through the activity portal and the shared minigame lifecycle. |
| `soccer_eval.rs` | 119 |  | 1 | L956: how a bot reads the pitch around the ball: the odds a pass gets through, how pressed a player is, and how good a pass to each team-mate is. |
| `soccer_match.rs` | 1242 | yes | 7 | Server-owned soccer match authority for the MMO005 restoration. |
| `soccer_pickups.rs` | 189 |  | 1 | L942: soccer power-ups as the live server ran them (capture `packets_soccer_minigame.pcapng`; client HUD switch at 0xb81414 and `Resources/CodeStringMappings.tx |
| `soccer_service.rs` | 2284 |  | 3 | Bounded native soccer lifecycle/wire service for the MMO005 restoration. |
| `social_chat.rs` | 1403 | yes | 11 | Chat packet handling and server-side chat policy. |
| `social_lists.rs` | 1897 | yes | 16 | Per-character friends and ignore lists, presence fanout, and volatile groups. |
| `soe.rs` | 611 | yes | 15 | Bounded legacy SOE framing and ordered receive state for reliable channel 0. |
| `soe_send.rs` | 359 | yes | 7 | Bounded channel-zero SOE reliable sending, without sockets or clock access. |
| `splash_screens.rs` | 193 | yes | 1 | Loading (splash) screens: which screens exist, which each destination shows, and the two ways the 2014 client takes them (P-games-window). |
| `spot_game.rs` | 607 | yes | 1 | Spot the Difference, client minigame type 1009 (MiniGameData 1040, 1042, 1044, the Games window rows 1087 to 1089): the movie `ForcePerception.gfx`, refereed by |
| `startup_catalogues.rs` | 279 |  | 2 | Pure builders for startup catalogue and status packets. |
| `startup_messages.rs` | 130 |  | 1 | Builders for startup packets whose client-facing layouts are currently understood well enough to serialize without consulting captured packet bytes. |
| `startup_selfdata.rs` | 1558 | yes | 12 | Opcode 12 (`SendSelfToClient`) reader and serializer. |
| `startup_snapshot.rs` | 994 | yes | 15 | Typed, capture-derived startup content. |
| `startup_world.rs` | 1081 |  | 93 | Typed builders for the captured world-content startup messages. |
| `station_cash.rs` | 2015 | yes | 33 | Station Cash wallet, Marketplace catalogue and ride orders (T230). |
| `studio.rs` | 122 | yes | 6 | Studio: a tiny loopback-only HTTP/1.1 endpoint for developer tooling. |
| `style_cards.rs` | 409 | yes | 4 | Style cards (item type 12): the 42/10-42/12 requests, the card-to-record rule, the 35/39 and 35/65 customization packets and the client tables a card resolves t |
| `supervised.rs` | 41 | yes | 1 | A clean stop for a server that another program runs (`freerealms-server`), the same on every system: with `--stop-with-stdin` the parent holds the write end of  |
| `sword_game.rs` | 779 | yes | 4 | Hack 'n' Slash, client minigame type 9 (MiniGameData 79, the Games window row 510): the sword testing movie `game_sword.gfx`, refereed by the server. |
| `terrain.rs` | 545 | yes | 44 | Ground heights from the client's terrain chunks, for developer teleports, NPC placement and enemy ground-following. |
| `tower_defense.rs` | 1270 | yes | 5 | L962: Tower Defense, client minigame type 14 (MiniGameData 150-161, 250-261 and 350-361; Games window rows 195-206, 520-540 and 549-551): the movie `towerdefens |
| `townsfolk_lines.rs` | 89 |  | 7 | What townsfolk say when nothing else is theirs to say: no greeting, no step's line and no quest line. |
| `trace.rs` | 267 | yes | 24 | Opt-in JSONL trace output shared by the local gateway and login binaries. |
| `trade.rs` | 1700 | yes | 15 | Player-to-player trade session service. |
| `treasure_war.rs` | 803 |  | 3 | Treasure War, MiniGameData 727 (the Games window row 1078): the rules, the cards and the computer opponent. |
| `treasure_war_table.rs` | 1072 | yes | 1 | Treasure War's tables: one player's run against the computer, and the game two players share through a lobby. |
| `trick_or_treat.rs` | 189 |  | 1 | Trick-or-Treat (Fanbyte FR_Quest:Trick-or-Treat, Tips). |
| `udp_wait.rs` | 114 | yes | 0 | One UDP receive that waits a moment and loses nothing. |
| `vehicle_parts.rs` | 507 |  | 1 | Vehicle loadouts: what the garage edits, the login self packet carries, and 137 and 139 move (sheet `kart-garage` section 5). |
| `world.rs` | 3173 | yes | 289 | Content-backed zone instances, player membership, and transfer staging. |
| `world_challenge.rs` | 2111 | yes | 5 | L937: in-world timed challenges, the client's minigame TYPE 1 ("SAMPLE"). |
| `world_events.rs` | 3483 | yes | 12 | T458: world events, part 1. |
| `world_notice.rs` | 165 | yes | 1 | `realm broadcast <text>`: one server-owned announcement for every online session. |
| `world_regions.rs` | 546 |  | 3 | T753: the shared world zone/region/place table (`data/content/regions.json`) and the position -> region/place lookup later zone slices call. |
| `world_text.rs` | 279 | yes | 14 | World Builder text: strings authored in-game get stable locale ids. |
| `zone_transition.rs` | 273 | yes | 15 | Original world scene transition packet (opcode 31, `ClientBeginZoning`). |

## admin

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `admin/audit.rs` | 278 |  | 26 | The staff audit log: one JSON row per staff write (who, when, what, on whom, before and after), in numbered segments `admin-audit/000001.jsonl`, ... |
| `admin/icons.rs` | 496 |  | 13 | Item icons for the GM panel (`GET /admin/icon/<item_id>`), read from the server operator's client install and never stored in the repository. |
| `admin/mod.rs` | 60 |  | 482 | GM panel (G1): the Admin Core. |
| `admin/moderation.rs` | 117 | yes | 4 | The panel's moderation ops (`POST /admin/api/players/{id}/moderate`). |
| `admin/names.rs` | 63 |  | 267 | The names the panel shows for ids the other routes give: jobs by profile id (`jobs.json`) and regional quests by id (`quests/*.json`), each quest's title throug |
| `admin/roles.rs` | 99 |  | 43 | Who may do what on the GM panel. |
| `admin/roster.rs` | 400 |  | 88 | Who is on the server: the online list, the all-players search and a player's profile. |

## bank

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `bank/mod.rs` | 509 |  | 482 | P-banking: personal storage on the client's own packets and window (wiki "Banking", added 2012-12-04). |

## bin

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `bin/freerealms-server.rs` | 323 | yes | 1 | `freerealms-server`: host a Free Realms Revival server from the command line, on Windows, Linux and macOS. |
| `bin/freerealms_server/admin.rs` | 557 | yes | 26 | The commands that talk to a running server or change its accounts. |
| `bin/freerealms_server/api.rs` | 254 | yes | 2 | The gateway's admin API (`osfr_gateway/admin_http.rs`) as this program uses it: loopback only, signed in with the console account's key. |
| `bin/freerealms_server/backup.rs` | 89 | yes | 2 | `backup` and `restore`: a plain folder with the settings, the players and the server's keys. |
| `bin/freerealms_server/config.rs` | 362 | yes | 43 | The one settings file, `server.conf`: `key = value` lines a person can read and change. |
| `bin/freerealms_server/doctor.rs` | 186 | yes | 1 | `doctor`: every reason the server might not start or not be reached, each with what to do. |
| `bin/freerealms_server/files.rs` | 838 | yes | 158 | The data folder. |
| `bin/freerealms_server/game.rs` | 234 | yes | 334 | The few files the server needs from its owner's own copy of the game, which we may not ship. |
| `bin/freerealms_server/mods.rs` | 171 | yes | 5 | `freerealms-server mods`: the host's world mods and look packs (`osfr_tools::mods`, docs/Modding.md). |
| `bin/freerealms_server/run.rs` | 640 | yes | 271 | `run`: start the game server, then the login server, watch both, and stop both cleanly. |
| `bin/freerealms_server/setup.rs` | 492 | yes | 23 | `setup`: a few questions, or flags; then the data folder, the settings file, the secrets, and copies of the world content and of the player's own game data. |
| `bin/freerealms_server/system.rs` | 538 | yes | 42 | What differs between Windows and the others: owner-only folders, the stop signals, and running as root. |
| `bin/osfr-account.rs` | 316 | yes | 3 | (R) Host-only account provisioning. |
| `bin/osfr-bot.rs` | 1530 | yes | 12 | Headless bot client: speaks the SOE UDP protocol to a local osfr-gateway, logs in like the native client (login, 13 ready, 10 loaded) and plays a scripted flow. |
| `bin/osfr-gateway.rs` | 4281 | yes | 20 | One local character and zone, using private reference initialization data. |
| `bin/osfr-login.rs` | 1690 | yes | 9 | Explicitly local native character creation/selection service. |
| `bin/osfr-splash.rs` | 29 | yes | 0 | Prints the `LoadingScreen.xml` the client reads from its install folder, built from `splash_screens.json` (`osfr_tools::splash_screens`). |
| `bin/osfr-terrain.rs` | 738 | yes | 0 | Build a zone's ground-height grid and, with `--obstacles`, its placed-object collision mesh from the client's terrain chunks. |
| `bin/osfr_gateway/admin_gifts.rs` | 159 | yes | 0 | gifts-codes: the panel's Gifts & Codes routes over `osfr_tools::gifts::admin`. |
| `bin/osfr_gateway/admin_grants.rs` | 169 | yes | 0 | A preview is a trial on a disposable copy. |
| `bin/osfr_gateway/admin_http.rs` | 1439 | yes | 0 | GM panel (G1): the web admin panel's HTTP API and files, served on their own threads. |
| `bin/osfr_gateway/admin_http_tests.rs` | 708 | yes | 0 | GM panel (G1) through the production path: a real `Server` with account-store sessions bound by handoff tickets (the L042 rig), the panel's listener on an ephem |
| `bin/osfr_gateway/admin_move.rs` | 208 | yes | 0 | L043: carry out a committed admin `realm move`. |
| `bin/osfr_gateway/admin_wire.rs` | 1176 | yes | 0 | gm-panel integration: the panel routes G1 registered, each wired to the facade its builder made, with one staff audit row (`admin::audit`) for every applied wri |
| `bin/osfr_gateway/admin_wire_tests.rs` | 1191 | yes | 0 | gm-panel integration: every wired route family through the production path (G1's panel rig: a real `Server`, L042 sessions, real HTTP, the world loop run by `Se |
| `bin/osfr_gateway/ambient.rs` | 284 | yes | 14 | T507/T552: the per-tick ambient animation pass for passive content NPCs. |
| `bin/osfr_gateway/b1_event_effects.rs` | 946 | yes | 0 | B1: one real event consumable per effect kind, pressed on the item bar through the gateway's own session path (`Session::dispatch_message`), seen by the owner a |
| `bin/osfr_gateway/boombox_routing.rs` | 1072 | yes | 1 | T461: the gateway side of `osfr_tools::boombox`. |
| `bin/osfr_gateway/cake_routing.rs` | 724 | yes | 0 | T557: the gateway side of `osfr_tools::placed_cakes`. |
| `bin/osfr_gateway/card_line.rs` | 86 | yes | 0 | The card service's line to the app that runs this server on a thread (`embedded`): what a TCP stream is to the card window of a PC, without a port that others o |
| `bin/osfr_gateway/card_listener.rs` | 2623 | yes | 0 | T770: the Card Duelist card service, a TCP listener beside the UDP gateway. |
| `bin/osfr_gateway/card_matches.rs` | 173 | yes | 0 | Card matches between two players on this server: tells `osfr_tools::card_match` which windows are open and who sits behind them, passes their commands on and se |
| `bin/osfr_gateway/character_admin.rs` | 601 | yes | 4 | G3 (gm-panel): the gateway host of `osfr_tools::character_admin`, the one facade G1's admin routes and the `realm give/take/coins <First Last> ...` chat words c |
| `bin/osfr_gateway/client_area_routing.rs` | 572 | yes | 1 | T457: the gateway side of `osfr_tools::client_areas`. |
| `bin/osfr_gateway/control.rs` | 198 | yes | 51 | Stop and save requests from the program that runs this server on a thread. |
| `bin/osfr_gateway/delivery.rs` | 525 | yes | 27 | Application-delivery framing for the gateway: one place that wraps an inner packet in the 5/1 tunnel the client decodes, builds a chat refusal, fans a server no |
| `bin/osfr_gateway/direct_packets.rs` | 154 | yes | 0 | Direct (unreliable) application packets: alone, or batched into a Multi frame. |
| `bin/osfr_gateway/dormant_fields.rs` | 43 | yes | 0 | Dormant by default: a shared field with nobody in it ticks once more, then sleeps. |
| `bin/osfr_gateway/encounter_invites.rs` | 224 | yes | 0 | T440 (Shared World slice 5): the group encounter invitation route. |
| `bin/osfr_gateway/f120_fishing_hour_reconnect.rs` | 624 | yes | 0 |  |
| `bin/osfr_gateway/f160_field_views.rs` | 499 | yes | 0 | F160: shared-field view reconciliation around readiness/world-load loss, and the per-recipient delivery isolation that keeps one full queue out of the tick. |
| `bin/osfr_gateway/f161_pet_adoption_persist.rs` | 460 | yes | 1 | F161: a pet adoption spends an inventory certificate and adds a pet in one session commit. |
| `bin/osfr_gateway/f261_pickup_reload.rs` | 235 | yes | 0 | F261: every opcode-31 begin-zoning makes the client reload its scene, so `Session::commit_outcome` passes that fact into `Gateway::bind_run_instance` and the st |
| `bin/osfr_gateway/f276_field_session_save.rs` | 219 | yes | 1 | F276: a refused field action through the real session writes no character save. |
| `bin/osfr_gateway/f3_derby_pose.rs` | 435 | yes | 0 | F3 (rc-0136 m-derby): a solo derby driven the way the client drives it. |
| `bin/osfr_gateway/f4_world_dressing.rs` | 160 | yes | 1 | rc-0136 F4: world dressing answers a click, through the socket path (`test_support::Table`, the shipped `data/content` with `data/release` laid over it, as a re |
| `bin/osfr_gateway/fishing_fixtures.rs` | 74 | yes | 3 | Wire builders shared by the gateway fishing regressions. |
| `bin/osfr_gateway/fotomat_routing.rs` | 296 | yes | 1 | T519: the Fotomat 156/2 and 115 through `Session::dispatch_message`, the same staging/commit/route path a socket datagram takes. |
| `bin/osfr_gateway/friends_routing.rs` | 900 | yes | 0 | Friends window requests: add (26/14), remove (26/15), answer a request (26/17) and ignore (26/30), read as the client writes them, with the target found among l |
| `bin/osfr_gateway/g3_character_admin.rs` | 754 | yes | 0 | G3: character and inventory editing through the production path, in account-store mode: a real `Server`, sessions bound by login tickets, chat through `Session: |
| `bin/osfr_gateway/gift_routing.rs` | 87 | yes | 0 | gifts-codes: the host half of the Claim window's gifts, ticked from `mail_routing::tick` (the realm's post, one parent, so the hub keeps no line for it). |
| `bin/osfr_gateway/gift_routing_tests.rs` | 480 | yes | 0 | gifts-codes through the production path: the L042 cast's account store, sessions bound by a real handoff ticket, Claim window packets and `realm redeem` through |
| `bin/osfr_gateway/gm_menu_routing.rs` | 223 | yes | 0 | L081: carry out an admin's GM wheel choice (`osfr_tools::player_gm_menu`) once the admin's message commits. |
| `bin/osfr_gateway/gm_panel_routing.rs` | 248 | yes | 0 | L072: the referee panel's `!gm` lines, answered here because only the gateway sees every player. |
| `bin/osfr_gateway/gm_powers_routing.rs` | 1033 | yes | 0 | G5: carry out the staff powers (`osfr_tools::gm_powers`) on live sessions. |
| `bin/osfr_gateway/gm_powers_tests.rs` | 614 | yes | 0 | G5: the staff powers through the production path, in account-store mode, on the L043 rig: a real `Server`, sessions bound by login tickets, `realm` chat through |
| `bin/osfr_gateway/group_arena.rs` | 480 | yes | 0 | T441 (Shared World slice 6): grouped players in one battle run share one arena. |
| `bin/osfr_gateway/group_play.rs` | 173 | yes | 0 | PB2 group play on the shared gateway, once per server tick (from `group_arena::tick`): 1. |
| `bin/osfr_gateway/house_visits.rs` | 616 | yes | 0 | T872 house visits: another player's lot, served to a visitor and kept live. |
| `bin/osfr_gateway/housing_directory.rs` | 452 | yes | 0 | Shared housing directory. |
| `bin/osfr_gateway/housing_directory_tests.rs` | 302 | yes | 0 |  |
| `bin/osfr_gateway/isolation.rs` | 217 | yes | 7 | The isolation boundary: one session's panic ends that session alone. |
| `bin/osfr_gateway/l011_vendor_save_failure.rs` | 534 | yes | 0 | L011 (Security Model S12/L8): a vendor purchase whose character save fails changes nothing and ends only that session. |
| `bin/osfr_gateway/l039_login_pose.rs` | 146 | yes | 0 | L039: a save whose open-world pose is off the map or deep under the terrain loads at the nearest warpstone through the production load (`Session::new` -> `load_ |
| `bin/osfr_gateway/l042_moderation.rs` | 730 | yes | 0 | L042 moderation through the production path: account-store sessions bound by a real handoff ticket, `realm` chat through `Session::dispatch_message` (gateway ro |
| `bin/osfr_gateway/l043_admin_move.rs` | 749 | yes | 0 | L043: admin `realm move` through the production path, in account-store mode: a real `Server` (its security log opened by `Server::new`), sessions bound by login |
| `bin/osfr_gateway/launch.rs` | 293 | yes | 49 |  |
| `bin/osfr_gateway/lead_trade_commit.rs` | 352 | yes | 0 |  |
| `bin/osfr_gateway/loop_pace.rs` | 163 | yes | 0 | Time the server's only loop took for itself. |
| `bin/osfr_gateway/mail_routing.rs` | 157 | yes | 0 | gm-panel G2: the host half of mail. |
| `bin/osfr_gateway/mail_routing_tests.rs` | 669 | yes | 0 | gm-panel G2: mail through the production path. |
| `bin/osfr_gateway/map_privacy_tests.rs` | 246 | yes | 0 |  |
| `bin/osfr_gateway/moderation.rs` | 138 | yes | 4 | L042: the host half of moderation. |
| `bin/osfr_gateway/offer_routing.rs` | 84 | yes | 0 | P-games-window: the one place every outgoing reply passes (`commit_outcome`) gives each minigame offer its Marketplace panel (`osfr_tools::offer_boosts`). |
| `bin/osfr_gateway/party_routing.rs` | 858 | yes | 0 | PB3: the gateway side of `osfr_tools::party_planner`. |
| `bin/osfr_gateway/party_routing_tests.rs` | 773 | yes | 0 | PB3: party planners and venues through the socket path. |
| `bin/osfr_gateway/paths.rs` | 30 | yes | 75 | Local gateway file layout beside the character save: Studio savestates, the social list, the W173 chat settings and the per-character state files. |
| `bin/osfr_gateway/pb2_group_play_tests.rs` | 227 | yes | 0 | PB2 group play through the shared gateway with three sessions and no sockets: the player wheel's Invite to Group, the member job on the group rows, and who a sh |
| `bin/osfr_gateway/pirates_routing.rs` | 122 | yes | 0 | Pirate's Plunder's line in the shared world (`osfr_tools::ship_combat::Queue`). |
| `bin/osfr_gateway/player_menu_routing.rs` | 81 | yes | 0 | W143/W163: the player click wheel (radial menu) on the shared gateway. |
| `bin/osfr_gateway/portrait_http.rs` | 589 | yes | 0 | L071: the optional portrait upload listener. |
| `bin/osfr_gateway/quest_emotes.rs` | 97 | yes | 0 | A 67/3 animation must advance only its sender and persist in the same dispatch. |
| `bin/osfr_gateway/quest_reward_save_failure.rs` | 1165 | yes | 0 | T258 (Security Model S12/L8): a quest-reward turn-in whose character save fails changes nothing and ends only that session. |
| `bin/osfr_gateway/quick_chat_routing.rs` | 152 | yes | 0 | What a player says: a quick-chat row, or typed text. |
| `bin/osfr_gateway/realm_routing.rs` | 405 | yes | 0 | The gateway side of realm events (`osfr_tools::realm_events`): once a tick it tells them who is where, what everyone did and which event enemies fell, and carri |
| `bin/osfr_gateway/report_routing.rs` | 98 | yes | 0 | Player reports (`osfr_tools::player_reports`), on a server started with `--player-reports FILE`. |
| `bin/osfr_gateway/room_routing.rs` | 470 | yes | 1 | The game lobby in the shared world: `osfr_tools::game_room` holds the rooms, this finds their players. |
| `bin/osfr_gateway/save_failure.rs` | 142 | yes | 0 | A failed save ends the session. |
| `bin/osfr_gateway/server_rules_tests.rs` | 445 | yes | 0 | The host's rules through the production path, on the L043 rig: a real `Server` in account-store mode, sessions bound by login tickets and `realm` chat, on this  |
| `bin/osfr_gateway/shared_field_fault.rs` | 198 | yes | 0 | A rule that breaks in a shared field: for one player it ends that player only; for all of them the field freezes and starts anew once it is empty. |
| `bin/osfr_gateway/shared_field_realm.rs` | 138 | yes | 0 | A realm event's enemies in the shared field: the shipped pack's events, moved to the test's place. |
| `bin/osfr_gateway/shared_field_save_failure.rs` | 165 | yes | 0 | A failed save in the shared-field tick ends only that player's session: three players bring one enemy down, one of the two shared rewards cannot be saved, and t |
| `bin/osfr_gateway/shared_field_tick.rs` | 553 | yes | 0 | The shared fields' tick: one simulation writer per field instance, for every player in it. |
| `bin/osfr_gateway/silent_runner.rs` | 60 | yes | 0 | A player whose connection drops while running. |
| `bin/osfr_gateway/slow_saves.rs` | 74 | yes | 0 | A log line for a save that kept the server's only loop, and so everybody, waiting on the disk. |
| `bin/osfr_gateway/spine_pins.rs` | 69 | yes | 0 | Bodies of the W127 directed-field and shared combat-budget pins. |
| `bin/osfr_gateway/stack_room.rs` | 49 | yes | 0 | Stack room for the session host. |
| `bin/osfr_gateway/startup_source.rs` | 31 | yes | 0 | T807: where a run takes its startup base from. |
| `bin/osfr_gateway/style_card_use.rs` | 403 | yes | 2 | T478: a style card through the gateway's real dispatch and commit path (`Session:: dispatch_message`): the player and the viewers in range get one 35/39, viewer |
| `bin/osfr_gateway/t006_guild_routing.rs` | 771 | yes | 0 | T006: the family-129 route through the real session dispatch and save path. |
| `bin/osfr_gateway/t006_guilds.rs` | 315 | yes | 0 | T006: family-129 guild routing. |
| `bin/osfr_gateway/t020_group_routing.rs` | 1396 | yes | 1 |  |
| `bin/osfr_gateway/t199_world_notice.rs` | 655 | yes | 1 | T199: `realm broadcast <text>` fanout through the real gateway dispatch and commit path. |
| `bin/osfr_gateway/t458_world_events.rs` | 1124 | yes | 0 | T458: world events through the gateway host. |
| `bin/osfr_gateway/t507_npc_ambient.rs` | 775 | yes | 0 | T507: passive content NPCs play the per-model ambient animation row, and every viewer that knows the actor receives the same 35/8 (client header reader `0x008d6 |
| `bin/osfr_gateway/t852_content_presence.rs` | 253 | yes | 0 | T852: a release server starts with the repository's `data/content` alone. |
| `bin/osfr_gateway/t889_shared_gateway.rs` | 998 | yes | 0 | T889: what two clients on one shared gateway get from a field enemy click, from the derby trainer, from the kart race NPC and from Pirate's Plunder's line. |
| `bin/osfr_gateway/test_access.rs` | 186 | yes | 0 |  |
| `bin/osfr_gateway/test_support.rs` | 979 | yes | 0 | Shared setup for the gateway binary's `#[cfg(test)]` session modules: one scratch directory, one `Options` initializer and one socket-less session fixture, so a |
| `bin/osfr_gateway/tests.rs` | 1993 | yes | 298 |  |
| `bin/osfr_gateway/tick_stats.rs` | 380 | yes | 0 | Gateway tick timing for the stress gate (T431, plan 3.6). |
| `bin/osfr_gateway/travel_routing.rs` | 231 | yes | 0 | Friend teleport (op 58): the host's side. |
| `bin/osfr_gateway/w163_trade_routing.rs` | 514 | yes | 0 |  |
| `bin/osfr_gateway/w173_chat_settings_routing.rs` | 622 | yes | 0 |  |
| `bin/osfr_gateway/world_event_routing.rs` | 250 | yes | 0 | T458: the gateway host's side of world events (`osfr_tools::world_events`). |
| `bin/soe-probe.rs` | 81 | yes | 0 | First transport slice only: the legacy SOE session handshake, on loopback. |

## card_match

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `card_match/tests.rs` | 380 |  | 298 | A match from the first click to the end, over a toy game: each seat is dealt a secret, and a move by the seat on turn passes the turn. |
| `card_match/wire.rs` | 577 |  | 190 | The card window's messages for a match between two players, both ways. |

## card_rules

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `card_rules/battle.rs` | 170 |  | 96 | A battle of two sides in one column, in the client's order (`10432540`). |
| `card_rules/known.rs` | 266 |  | 68 | Which cards the engine can run. |
| `card_rules/moves.rs` | 232 |  | 98 | Cards on their way: drawn, turned up as points or flips, moved, and gone to the discards. |
| `card_rules/play.rs` | 619 |  | 84 | One match as the server runs it. |
| `card_rules/replay.rs` | 282 |  | 133 | Holds the engine against games the original engine played with itself. |
| `card_rules/reveal.rs` | 138 |  | 1 | Looking at cards, and what the other window is told a hidden card is. |
| `card_rules/run.rs` | 878 | yes | 271 | Playing the scripts: a turn, the cards and abilities in it, hunting, battle and points. |
| `card_rules/script.rs` | 575 |  | 27 | Reader of the card scripts (`tcg/data/archetypes`): three archives of zlib streams holding cards (`index.dat`), actions (`actionIndex.dat`) and rules (`ruleInde |
| `card_rules/table.rs` | 417 |  | 232 | The things on the table of one match and their numbers. |
| `card_rules/world.rs` | 713 | yes | 289 | The state of one match as the scripts see it, and the answers to their questions. |

## character_admin

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `character_admin/live.rs` | 663 |  | 251 | G3: the gameplay half of `crate::character_admin`, compiled as a child of `gameplay` (`gameplay/admin_move.rs` includes it). |
| `character_admin/mod.rs` | 929 |  | 482 | G3 (gm-panel): staff character and inventory editing, the plain types and the parts that need no session. |
| `character_admin/quest_set.rs` | 187 |  | 0 | G3: the quest engine's staff setter, compiled as a child of `quest_engine` (which includes this file) so an edit keeps the engine's own bookkeeping (pending off |

## derby

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `derby/bank_route.rs` | 87 |  | 0 | A heightfield alone cannot distinguish the back of a raised bank from a ramp. |
| `derby/banks.rs` | 138 |  | 8 | A bounded survey over the coarse road. |
| `derby/barriers.rs` | 241 |  | 3 | Planar steering guides at chassis height, not a replacement for the client's collision mesh. |
| `derby/evasion/tests.rs` | 699 |  | 298 |  |
| `derby/evasion.rs` | 159 |  | 0 | Reconstructed difficulty policy. |
| `derby/grid.rs` | 353 |  | 46 | Each 34/10 carries the full start matrix; native 34/18 returns the same car to that matrix (009f39b0, 00c56c60, 00c5fd21). |
| `derby/motion.rs` | 702 |  | 14 | Reconstructed rival dynamics. |
| `derby/pair_contact.rs` | 533 |  | 0 |  |
| `derby/pincer.rs` | 155 |  | 0 | Opportunistic Derby pincers (R). |
| `derby/podium.rs` | 85 |  | 0 | Rank is public; a car's route and vulnerability are not. |
| `derby/pose_rate_tests.rs` | 33 |  | 0 |  |
| `derby/ramp_tests.rs` | 205 |  | 0 |  |
| `derby/repair.rs` | 118 |  | 19 |  |
| `derby/room.rs` | 292 |  | 41 | A derby with several human drivers, as a game lobby's room runs it: the seats are set before the start, the lobby's countdown is the Go, and a driver who leaves |
| `derby/tactics.rs` | 158 |  | 1 | Reconstructed Derby target preferences. |
| `derby/wreck.rs` | 27 |  | 3 | A disabled rival still falls until supported. |

## derby_gateway

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `derby_gateway/hosted.rs` | 607 |  | 9 | A derby played from the game lobby: one match, several human drivers. |

## encounter

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `encounter/acts.rs` | 1052 |  | 9 | The engine side of the brain: applying acts, and the points where the engine tells the brain that something happened. |
| `encounter/arena.rs` | 991 |  | 74 | One battle run's lifecycle: the shared arena, joining and leaving, the win and the knockout. |
| `encounter/arena_ai.rs` | 1638 |  | 1 | One battle run's enemy simulation: each enemy's brain memory, attack clocks, walk set and attacks in flight, and the solo and the shared enemy tick. |
| `encounter/battle_drops.rs` | 203 |  | 0 | T658: chance item drops on a field-battle win (`drops` rows in `field_battles.json`). |
| `encounter/battle_items.rs` | 240 |  | 1 | L088 (Sanctuary port P4c): battle items, the orbs and spheres thrown from the item bar. |
| `encounter/behaviour.rs` | 689 |  | 42 | Enemy behaviour rows: the `behaviours.json` presets, a row's own overrides and the engine's per-enemy lookup. |
| `encounter/brain/program.rs` | 924 |  | 4 | The behaviour language as loaded data: one stance, a list of when / if / do rules and the attacks they name (combat design 8.1, 8.2), with the load-time limits  |
| `encounter/brain/step.rs` | 352 |  | 222 | One decision of one enemy: what it remembers between decisions and the pure function that turns a view into acts (combat design 8.3). |
| `encounter/brain.rs` | 179 |  | 11 | The behaviour language's runtime: one stance plus when / if / do rules per enemy (combat design section 8). |
| `encounter/card.rs` | 332 |  | 119 | The encounter's start card (41/114 EncounterDetailsResponse) and the goal rows it lists. |
| `encounter/combat_rules.rs` | 340 |  | 9 | Combat rules that are timing and chance, not scale: the attack gate, energy, critical hits, job identity, the knockout timers and the death delay. |
| `encounter/combat_scale.rs` | 561 |  | 32 | The combat scale: how hard players hit, how tough they are, which levels open each weapon tier, and how enemy rows follow. |
| `encounter/director/bind.rs` | 2327 |  | 63 | The engine side of a fight: loading the files, turning a roster into engine rows, and carrying out what a run asks for (spawns, the exit door, goal rows, the sc |
| `encounter/director/entrances.rs` | 796 |  | 25 | The actors a player clicks to open a dungeon or a battle (`entrances.json`): a dungeon's door at its point of interest, a wandering battle's starter creature, a |
| `encounter/director/fight.rs` | 2332 | yes | 82 | One fight file (`data/content/fights/<id>.json`, combat design section 10): its shape, the load-time checks and the roster every run of it uses. |
| `encounter/director/grexan.rs` | 190 | yes | 0 | Fanbyte FR_Place_Grexan_s_Camp_7403b385: Buttercup's rescued pet fights and can die. |
| `encounter/director/rehearsal.rs` | 345 |  | 1 | Studio runs the edited roster in a private arena. |
| `encounter/director/run.rs` | 1291 | yes | 271 | One fight in progress, as a pure state machine (combat design sections 10 and 11): it reads facts (`on_fact`) and the clock (`tick`) and answers with what the e |
| `encounter/director.rs` | 247 | yes | 24 | Fights as data: waves, objectives, the fight script, the exit door and the knockout limit (combat design sections 10 and 11). |
| `encounter/facts.rs` | 139 |  | 68 | What a fight reports to the rest of the server: kills and fight events (combat design section 12). |
| `encounter/field.rs` | 1317 |  | 279 | Overworld field enemies and battle markers at runtime: wander and chase AI and the battle start screen. |
| `encounter/field_camps.rs` | 229 |  | 8 | T892: camp enemies. |
| `encounter/field_content.rs` | 505 |  | 2 | Field content loading, validation and staged reloads (`field_enemies.json`, `field_battles.json`), and the quest pin's lookups over the loaded rows. |
| `encounter/field_marker.rs` | 90 |  | 0 | T879: the combat marker an enemy or battle spawner shows on the minimap, a 35/10 notification of kind 3 ("Combat") sent after the actor's 35/2. |
| `encounter/field_realm.rs` | 346 |  | 0 | The enemies of realm events (`crate::realm_events`) in the shared field: loaded hidden with the camps, put up fresh for the players taking part, and with area a |
| `encounter/field_rewards.rs` | 706 |  | 2 | Field-kill rewards: the bounded level-band table, the one coin/job-XP payout and the one quest event each credited player present at the claim receives for a se |
| `encounter/kits/cast.rs` | 724 |  | 53 | The engine side of a kit cast: refusals, the strike applied through the engine's own hit path, energy, traits, helpers, and the facts quests read. |
| `encounter/kits/equipment.rs` | 295 |  | 98 | Worn PassiveAbilityId values, distinct from job traits and slot-7 active abilities. |
| `encounter/kits/status.rs` | 648 |  | 115 | `status_effects.json`: one status table and one book for players and enemies alike, so a stun from a kit ability and a stun from an enemy attack are the same co |
| `encounter/kits/table.rs` | 1027 |  | 232 | `weapon_kits.json`: the kit table, read once and resolved so a cast needs no lookups. |
| `encounter/kits.rs` | 665 |  | 19 | The 2014 weapon kits: the action bar comes from the weapon, and one resolver turns a slot press into a strike (combat design section 6). |
| `encounter/load.rs` | 250 |  | 451 |  |
| `encounter/looping.rs` | 24 |  | 4 | Effects the client never ends by itself: named `..._loop` in its `ActorCompositeEffectDefinitions`, and without the `defaultLifeTime` that ends others of that n |
| `encounter/pacing.rs` | 422 | yes | 6 | Instance pacing (the owner, rc-0136, 2026-11-11). |
| `encounter/pickups.rs` | 584 |  | 33 | Personal ground pickups. |
| `encounter/power_up_use.rs` | 153 |  | 0 | T222: the held combat power-up on its own action-bar key. |
| `encounter/restore.rs` | 278 |  | 42 | L085 (Sanctuary port P4a): a potion's heal over time. |
| `encounter/revive.rs` | 228 |  | 13 | Knockout and revive: the respawn window, the client's resume request and the reconstructed revive rules (moved out of `encounter.rs` by T402). |
| `encounter/scale/catalogue.rs` | 166 |  | 199 | The enemy catalogue: the kinds of `enemies.json` as the live engine reads them (combat design section 7). |
| `encounter/scale.rs` | 197 |  | 72 | Combat numbers by rank and tier: the one place kits, the brain and the director ask for health and damage (combat design section 5), and the enemy catalogue (se |
| `encounter/shared.rs` | 850 |  | 251 | Shared field state: one overworld enemy simulation per instance, shared by every participant, and its engine entry points. |
| `encounter/sim.rs` | 225 |  | 8 | The simulate-a-clear the balance tools and the pacing test share (rc-0136, enemy tuning): a scripted solo player of a job and level plays one fight on a copy of |
| `encounter/skills.rs` | 703 |  | 8 | Job skills: abilities, damage over time, buffs, stuns, mitigation, energy and critical hits. |
| `encounter/skirmish.rs` | 174 |  | 3 | (R) A field creature outside open combat is a way into a fight, not a second target. |
| `encounter/strikes.rs` | 280 |  | 5 | Direct hits and shared enemy-death settlement for players and allies. |
| `encounter/threat.rs` | 95 |  | 4 | L083 (Sanctuary port P2): a field enemy's threat table. |
| `encounter/wire.rs` | 927 |  | 190 | Every combat packet writer (combat design section 4). |
| `encounter/wire_templates.rs` | 469 |  | 0 | Combat wire data: the values and captured packets that are bytes, not rules (combat design section 4). |

## gameplay

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `gameplay/achievement_events.rs` | 199 | yes | 0 | Achievement events that no quest event carries: coins earned, the store screen, Dress Up!, a tipped cow and a launched Rocket Ship. |
| `gameplay/admin_move.rs` | 300 | yes | 0 | L043: `realm move <character> <warpstone name / x z / x y z>`, for admins only. |
| `gameplay/areas.rs` | 207 | yes | 16 | A visit to an area of the content (`crate::areas`), in the housing pattern: a door keeps the world pose and zones the player in, every save made inside holds th |
| `gameplay/card_launch.rs` | 269 | yes | 1 | T765: Trading Card Game launch glue for `Gameplay`; the run and ticket rules live in `crate::card_game::Launches`. |
| `gameplay/checkers_table.rs` | 138 | yes | 0 | L104: the checkers table's glue for `Gameplay`: Play on the Games window row offers the table, and its lifecycle and movie packets route to it. |
| `gameplay/coin_authoring.rs` | 480 | yes | 0 | T525: live coin authoring (`realm coin place/move/unbind/list`), Admin-only by the existing realm role gate (`account_store::can_run_realm_command`, unknown com |
| `gameplay/collection_pickup.rs` | 745 | yes | 1 | T450: exploration coins. |
| `gameplay/combat_sim.rs` | 193 | yes | 1 | The developer balance tools `realm sim` and `realm fightlog`, moved out of `gameplay.rs` by the combat seam. |
| `gameplay/content_presence.rs` | 223 | yes | 1 | T852: a gameplay load starts with the content its directory actually carries. |
| `gameplay/content_reload.rs` | 397 | yes | 1 | Developer hot reload of authored content: battles, enemies, abilities. |
| `gameplay/crafting.rs` | 1111 | yes | 15 | Crafting and gathering: the five movie gate, cancel and tick paths, the gather start and the server-side appliers for their staged outcomes. |
| `gameplay/daily_wheel.rs` | 151 | yes | 1 | Daily wheel glue for `Gameplay`; the rules, the 143 spin count, the movie's messages and the run live in `crate::daily_wheel`. |
| `gameplay/dance_off.rs` | 83 | yes | 1 | T538: the dance-off's gameplay side. |
| `gameplay/derby_room.rs` | 120 | yes | 0 | A lobby room's derby, as one driver's `Gameplay` sees it: the room's limits, the seat, and the first tick after the countdown, when this driver switches job and |
| `gameplay/derby_rows.rs` | 31 | yes | 12 | Derby row selection at ordinary NPC entry (T791). |
| `gameplay/derby_session.rs` | 380 | yes | 0 | Derby gameplay integration: job switching, completion payout, cancellation and session ticking. |
| `gameplay/developer_chat.rs` | 78 | yes | 1 | The developer `realm` routes, moved out of the opening's chat path (rc-0136, enemy tuning): a realm that runs without the opening content (the shipped `data/con |
| `gameplay/developer_teleport.rs` | 626 | yes | 2 |  |
| `gameplay/encounter_rewards.rs` | 183 | yes | 2 | Encounter payout application: one reward at a time, with the live wallet and active job deciding whether the pair can be represented. |
| `gameplay/field_battle/rehearsal_tests.rs` | 229 | yes | 0 |  |
| `gameplay/field_battle.rs` | 417 | yes | 1 | Field-battle start screen, prize preflight and arena entry. |
| `gameplay/fishing_scene.rs` | 213 | yes | 2 | T514: a fishing round at a hole whose scene the client has (`client_scene_cached`) is fished in that scene, in the housing pattern (`gameplay/housing.rs`). |
| `gameplay/group_arena.rs` | 104 | yes | 0 | T441: a group's shared battle run, as one member's gameplay sees it. |
| `gameplay/harley.rs` | 371 | yes | 0 | Hog Wild Harley. |
| `gameplay/holiday_treats.rs` | 71 | yes | 0 | The current player's Pixiewood route, including unbound ambient actors. |
| `gameplay/hosted_chess.rs` | 126 | yes | 0 | A lobby game, as one player's `Gameplay` sees it: the offer, and the World's table lent around one message. |
| `gameplay/housing.rs` | 536 | yes | 38 | Player housing in the world session (lead, 2026-10-20, slice 1): the client asks for its houses (127/23 grant, 127/14 list), enters one (127/19) and leaves (127 |
| `gameplay/identity.rs` | 60 | yes | 83 | A character's identity entering its progression save. |
| `gameplay/item_requests.rs` | 74 | yes | 0 | Mystery chest requests, answered before the shared 42 inventory branch, and the 35/6 an equip change sends neighbours (moved out of the `gameplay.rs` hub). |
| `gameplay/item_use.rs` | 747 | yes | 1 | The item bar and the consumable effect stack on `Gameplay` (W146, T474). |
| `gameplay/jobs.rs` | 542 | yes | 90 | Job selection, trainer learning and starter outfits. |
| `gameplay/kart_garage.rs` | 1136 | yes | 2 | The Kart & Demo Derby Garage, first slice (sheet `kart-garage`): the Games row shows the offer with the encounter's Kind at 12, and Go zones the player into `sg |
| `gameplay/kart_rows.rs` | 24 | yes | 8 | L930: kart row selection at entry (the derby's `derby_rows.rs`, for the kart race). |
| `gameplay/knockout.rs` | 50 | yes | 25 | Knockout on the gameplay side: field damage that can knock the player out, and the paid revive back up. |
| `gameplay/l1208_opening_twins.rs` | 160 | yes | 0 | L1208: an opening stage and a regional quest record can be the same client quest (one title id: Fighting off the Pack 910007 = Fighting the Pack 3000009). |
| `gameplay/live_events/presents/tests.rs` | 330 | yes | 298 |  |
| `gameplay/live_events/presents.rs` | 182 | yes | 3 | FRX-120: the 2012 Big Present #3 (Polar Bear). |
| `gameplay/live_events/truffles.rs` | 37 | yes | 0 | Fenwink gives five of a single flavor for trading (FR_Quest:Truffle_Shuffle). |
| `gameplay/live_events.rs` | 843 | yes | 7 | T418: live events an admin opens and closes while the world runs. |
| `gameplay/matchmaking_route.rs` | 60 | yes | 0 | Matchmaking list/stat replies, the empty in-progress list, and the lobby close request. |
| `gameplay/minigame_credit.rs` | 44 | yes | 0 | (R) T787: one settled server minigame reports its result facts to the quest engine. |
| `gameplay/mitch.rs` | 359 | yes | 0 | Going to Set it Straight. |
| `gameplay/movie.rs` | 239 | yes | 59 | The six crafting and gathering movies (L103: Mail Sorting the sixth): gate order, busy row and fixed refusals. |
| `gameplay/music_stand_tests.rs` | 261 | yes | 0 | Feeling the Beat! |
| `gameplay/music_table.rs` | 110 | yes | 0 | L961 (L123's engine): Feeling the Beat!'s glue for `Gameplay`: Play on a Games window row or a song picked at a music stand offers that game, and its lifecycle  |
| `gameplay/noggle_pads.rs` | 250 | yes | 0 | Global.Text 29654–59, 440091–93; fr_quest_noggle_interrupted_f1f1c5.html:200: power the small pads to reach the large ones. |
| `gameplay/npc/bank.rs` | 320 | yes | 18 | P-banking's gameplay side: a banker or Storage Vault click, the storage numbers, a move and the Coin Shop's bank upgrades. |
| `gameplay/npc/dressing.rs` | 162 | yes | 6 | rc-0136 F4: world dressing that answers a click. |
| `gameplay/npc/mailbox.rs` | 195 | yes | 3 | Mail's gameplay side (gm-panel G2). |
| `gameplay/npc/sc_display.rs` | 98 | yes | 0 | F3 (rc-0136, owner: "sellable sc mounts and pets aren't clickable to open the shop menu in the overworld"): the Station Cash ride and pet displays that stand in |
| `gameplay/npc.rs` | 2687 | yes | 183 | NPC interaction router: the 26/x, 45/7, 49/x, 165/x and 66/x families, NPC visibility, and the dialogue, merchant and quest-offer packet builders. |
| `gameplay/npc_quests.rs` | 894 | yes | 80 | NPC quest glue: catalogue binding, breadcrumbs, eligibility and quest events for NPC interactions. |
| `gameplay/npc_turnin.rs` | 57 | yes | 0 | Saved turn-in replay: a pending 49/13 end screen is re-sent only in a batch that also carries its opener's 35/2 AddNpc, on both the per-session and shared-field |
| `gameplay/occupation.rs` | 436 | yes | 10 | What a player is doing right now, and what each activity blocks. |
| `gameplay/offer_extras.rs` | 164 | yes | 0 | P-games-window: the shared minigame window's extras on `Gameplay`: the offer's Marketplace panel (`crate::offer_boosts`) and the loading screens (`crate::splash |
| `gameplay/opening_quests.rs` | 59 | yes | 0 | Opening quest commands and payout into inventory and the NPC journal. |
| `gameplay/ordinary_quit_routing.rs` | 87 | yes | 0 |  |
| `gameplay/outcome_merge.rs` | 49 | yes | 0 | How a staged `Outcome` joins the one being built. |
| `gameplay/own_cheats.rs` | 160 | yes | 0 | The host's rules (`server_rules`) inside one character's game: the few cheats a player may use on themselves, the mark a cheat leaves on the character, the star |
| `gameplay/pet_quest.rs` | 26 | yes | 0 | T788: the accepted pet trick feeds the quest engine. |
| `gameplay/pirates_arena.rs` | 970 | yes | 1 | L963: Pirate's Plunder's match shell for `Gameplay`. |
| `gameplay/placement_watch.rs` | 618 | yes | 0 | Per-session watch of the live-world placement table. |
| `gameplay/portal_games.rs` | 329 | yes | 1 | L095/L097: Games window glue for `Gameplay`: the live rows over the assembled catalogue, the per-player lists, and Play for the kart race and the derby. |
| `gameplay/power_up_use.rs` | 270 | yes | 0 | T222: the held combat power-up's use request and its own key slot. |
| `gameplay/profile_outfit.rs` | 46 | yes | 0 | Public appearance updates after a profile or outfit change. |
| `gameplay/progression.rs` | 815 | yes | 17 | Progress-driven achievements over authoritative gameplay state. |
| `gameplay/quest_combat/group_credit.rs` | 343 | yes | 0 | PB2: quest credit a group shares. |
| `gameplay/quest_combat.rs` | 649 | yes | 1 | What a fight's outcome means for quests (combat design section 12). |
| `gameplay/quest_delivery.rs` | 353 | yes | 1 | T786 (R): a Talk step that hands items to an NPC. |
| `gameplay/quest_pickups/grexan.rs` | 142 | yes | 0 | Two independent personal rescues in Grexan's Camp. |
| `gameplay/quest_pickups/trail_medic.rs` | 85 | yes | 0 | The incidental casualties on the Medic's route are not the fighting escorts. |
| `gameplay/quest_pickups.rs` | 737 | yes | 0 | T503: quest-only pickup nodes. |
| `gameplay/quest_use.rs` | 54 | yes | 0 | T789: accepted ability and item uses feed the quest engine. |
| `gameplay/redeem.rs` | 121 | yes | 6 | L081: `realm redeem [code]` for every player and `realm code ...` for admins: the GM panel's `!redeem` and `!code` (Sanctuary PR #163 protocol). |
| `gameplay/reward_adoption.rs` | 267 | yes | 0 | D004: minigame reward adoption regressions. |
| `gameplay/rides/pet_earn.rs` | 255 | yes | 0 | Earned pets in `Gameplay`: the verified facts that move a pet's earn counters, and the tick step that hands over the pets they earn. |
| `gameplay/rides/pet_treasure.rs` | 113 | yes | 0 | T533: the owner's pet treasure chest in `Gameplay`: the world tick of the hunt and the click (26/8) that opens the chest. |
| `gameplay/rides.rs` | 845 | yes | 22 | Ride and pet glue for `Gameplay`; the rules live in `crate::mounts` and `crate::pets`. |
| `gameplay/s15_npc_transactions.rs` | 914 | yes | 0 | T254 / restructure S15 step 0: one 26/10 NPC menu choice is one transaction. |
| `gameplay/s6_characterization.rs` | 803 | yes | 1 | Private fixture checks that need server-internal movie clocks or private appliers. |
| `gameplay/sc_earnings.rs` | 198 | yes | 0 | T229: Station Cash earned by server-verified completions. |
| `gameplay/seeds.rs` | 39 | yes | 19 | (R) Deterministic seams for tests and offline fixtures. |
| `gameplay/shared_content.rs` | 231 | yes | 1 | The big parts of a content folder every login shares (`content_cache`), built once in the order one session's load needs them. |
| `gameplay/soccer_session.rs` | 166 | yes | 0 | Starting a soccer match: the Games window row, a soccer gate, or the row an open quest names (L932). |
| `gameplay/spot_table.rs` | 92 | yes | 0 | Spot the Difference's glue for `Gameplay`: Play on a Games window row or a telescope offers that game, and its lifecycle and movie packets route to it. |
| `gameplay/startup_health.rs` | 69 | yes | 1 | The active job's level sets the encounter's max health, and a world reload's startup stream (index 33, 38/1) reports that health instead of the captured 400/400 |
| `gameplay/style_card_use.rs` | 175 | yes | 2 | Style cards: 42/10 UseStyleCard and 42/12 UseStyleCardByItemRecord change the character's look, consume one card, and tell the player and everyone nearby (35/39 |
| `gameplay/style_card_use_tests.rs` | 492 | yes | 0 | T478: 42/10 and 42/12 through `Gameplay::handle_in_world`, the router the gateway calls, on both content shapes: the open world (`Gameplay::handle`) and the ope |
| `gameplay/sword_table.rs` | 97 | yes | 0 | Hack 'n' Slash's glue for `Gameplay`: Play on the Games window row offers the game, and its lifecycle and movie packets route to it. |
| `gameplay/t013_objective_events.rs` | 2740 | yes | 2 |  |
| `gameplay/t018_station_refresh.rs` | 273 | yes | 0 |  |
| `gameplay/tower_defense_table.rs` | 131 | yes | 0 | L962: Tower Defense's glue for `Gameplay`: Play on a Games window row offers that game, and its lifecycle and movie packets route to it. |
| `gameplay/travel.rs` | 817 | yes | 23 | Travel: the Atlas table as content, the friend teleport and the rescues that keep a player from being stranded. |
| `gameplay/treasure_war_table.rs` | 167 | yes | 1 | Treasure War's glue for `Gameplay`: Play on the Games window row, the client's own card doors (they send the same join) or the arena keeper offers a game agains |
| `gameplay/w104_quest_tests.rs` | 505 | yes | 0 |  |
| `gameplay/w64_regional_quest_tests.rs` | 3288 | yes | 0 |  |
| `gameplay/w95_vendor_coin_store_regressions.rs` | 175 | yes | 0 |  |
| `gameplay/world_challenge/tests.rs` | 1274 | yes | 298 | L937: the in-world challenge through the real packet path: the giver's 26/8 menu, the 26/10 choice, the client's Go (39/5), clicks (26/8), the tick, and the end |
| `gameplay/world_challenge.rs` | 632 | yes | 5 | L937: in-world timed challenges (client minigame TYPE 1) in `Gameplay`. |

## gateway

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `gateway/admin_move.rs` | 176 | yes | 0 | L043: the moved character's side of an admin `realm move`. |
| `gateway/application_preload.rs` | 109 | yes | 0 | Application requests handled around the gateway's pre-world gate: W174's accepted and discarded quiet list, and the login-time Fotomat 156/2 that the client sen |
| `gateway/companions.rs` | 70 |  | 4 | Ride and pet glue on a session gateway (W162/W177), moved verbatim from the hub (T458). |
| `gateway/encounter_join.rs` | 50 |  | 0 | T440: the invited member's side of a group encounter. |
| `gateway/group_arena.rs` | 220 | yes | 0 | T441: a group's shared battle run, as one session's gateway sees it: lend the World's arena to the engine around one staged action, and the member-side steps of |
| `gateway/radial_routing.rs` | 204 |  | 0 |  |
| `gateway/staff.rs` | 159 |  | 7 | Staff `realm` words on a session gateway: `realm role` and the L042 moderation commands, and (gm-panel G2) every mail packet, `crate::mail::chat`. |
| `gateway/staging.rs` | 21 | yes | 5 |  |
| `gateway/startup_source.rs` | 178 | yes | 0 | Where the gateway's startup base comes from: the validated capture folder (`--reference`, lab use) or the repo's own `<content>/startup/` files, which need no c |
| `gateway/startup_stream.rs` | 202 |  | 0 | The login/ready startup stream: the typed snapshot's 46 messages with their live substitutions. |
| `gateway/trade_bridge.rs` | 36 |  | 0 | Trade bridges on a session gateway (W163/W172). |

## gifts

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `gifts/admin.rs` | 246 | yes | 26 | The GM panel's Gifts & Codes tab (`osfr_gateway/admin_gifts.rs` serves it): browse the catalog, send a gift straight into a player's Claim window, make a code f |
| `gifts/claim/receipt/tests.rs` | 322 |  | 298 |  |
| `gifts/claim/receipt.rs` | 278 |  | 14 | The final atomic replace (character save, or inbox for an item code) commits the payout. |
| `gifts/claim.rs` | 535 | yes | 73 | The client's Claim window (`HandlerClaimSystem`, Marketplace > Claim) for gifts, answered by the gateway before gameplay sees the packet (`Gateway::staff_packet |
| `gifts/mod.rs` | 1076 |  | 482 | Gifts and codes (gifts-codes piece, owner 2026-11-11): the original's free items, from the website profile page's ad offers and from published codes, handed out |

## gm_powers

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `gm_powers/mod.rs` | 373 |  | 482 | G5: staff powers for the original 2014 client: spectate, invisible, freeze, follow, bring, goto, send, waypoints and the fly exemption. |
| `gm_powers/tests.rs` | 386 |  | 298 |  |
| `gm_powers/waypoints.rs` | 114 |  | 5 | G5: each staff member's saved spots (`realm waypoint save/go/list/del`), keyed by account. |

## guilds

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `guilds/rename.rs` | 228 |  | 15 | Guild naming: 129/13 is a direct request. |

## housing_service

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `housing_service/creative.rs` | 134 |  | 3 | T870 creative decorate catalog: every row of `housing_fixtures.json` is placeable without owning it, and a piece placed that way never becomes an item. |
| `housing_service/surfaces.rs` | 311 |  | 4 | (R) A finish is a reusable bag item, not an actor the player can place or pick up. |
| `housing_service/teleport.rs` | 168 |  | 34 | Same-lot pad routing (R). |

## mail

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `mail/admin.rs` | 348 | yes | 26 | The mail facade every front end calls: G1's `/admin/api/mail*` routes and the `realm mail` chat command (`chat.rs`, started by the gateway host). |
| `mail/chat.rs` | 624 | yes | 152 | Mail in the player's own session, answered by the gateway before gameplay sees the packet (`Gateway::staff_packet`): the chat commands, a town postbox click and |
| `mail/mod.rs` | 587 |  | 482 | Staff and system mail (gm-panel G2): one mailbox per character, sends to one, several or everyone, the "You have N new messages" notice, and claim, read and del |

## mods

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `mods/basics.rs` | 475 | yes | 8 | What a format 2 mod adds by number, and the limits both sides hold it to. |
| `mods/items.rs` | 275 |  | 265 | New items of a format 2 mod: `server/items.json`, rows with names for their fields, becomes rows of the item table (`inventory_item_table.rs`), so the server tr |
| `mods/named.rs` | 35 | yes | 94 | Which packs of this server a player's launcher has put into the player's client. |

## name_filter

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `name_filter/chat.rs` | 318 | yes | 152 | Listed words in free text are starred out, and nothing else changes. |

## npc_ambient

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `npc_ambient/schedule.rs` | 340 |  | 23 | T552: the schedules fixed at load from the placed content actors: conversation groups, idle loops and look-at actors, and the `due` rule of each. |
| `npc_ambient/tests.rs` | 556 |  | 298 |  |
| `npc_ambient/wire.rs` | 72 |  | 190 | T507/T552: the three ambient wire bodies and the update that owns them. |

## obstacles

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `obstacles/paged.rs` | 297 |  | 1 | One `OSFROBS1` zone read cell by cell from its file. |

## party_planner

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `party_planner/mod.rs` | 567 |  | 482 | Party planners and their venues (the early-2010 party update, PB3). |
| `party_planner/tests.rs` | 294 |  | 298 |  |
| `party_planner/wire.rs` | 204 |  | 190 | The packets a party uses, all the client's own. |

## pathing

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `pathing/detour.rs` | 172 |  | 1 | (R) A way around the things that stand on a straight stretch of a Take Me There route. |

## pets

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `pets/earn.rs` | 504 |  | 19 | Earned pets: a pet is a reward for playing, never a coin purchase (owner decision 2026-11-09). |
| `pets/grooming.rs` | 385 |  | 4 | T488: pet grooming and petting. |
| `pets/idle.rs` | 494 |  | 70 | T531: pet idle life and thought bubbles. |
| `pets/treasure.rs` | 611 |  | 10 | T533: pet treasure. |
| `pets/tricks.rs` | 420 |  | 10 | T489: pet tricks. |

## player_reports

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `player_reports/kept.rs` | 206 |  | 100 | What the host keeps of one player's report about another, and how it is read. |

## realm_events

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `realm_events/ledger.rs` | 370 |  | 56 | What must survive a restart, in one file beside the account store: the weekly goals, the task boards, the slots that ended, and every reward still owed. |
| `realm_events/run.rs` | 694 | yes | 271 | The running events: slots, places, the four goals and who helped. |
| `realm_events/tests.rs` | 448 |  | 298 | The shipped pack is the fixture: what it says must load, scale, start over and pay once. |

## ship_combat

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `ship_combat/battle.rs` | 302 |  | 96 | Cannon fire between ships: the guns a ship carries, the balls in the air and the hulls they strike. |
| `ship_combat/captains.rs` | 582 |  | 3 | The AI captains: the ships the server sails beside the player. |
| `ship_combat/fleet.rs` | 629 |  | 3 | A Pirate's Plunder match shared by its players: the round (`Plunder`), the match's states on one clock, and each player's own way in and out. |
| `ship_combat/navigation.rs` | 109 |  | 2 | The gateway's own per-zone GCNK heights and placed-object meshes. |

## world_challenge

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `world_challenge/buckets.rs` | 179 |  | 1 | Rainchaser's games: the pickup and its matching return are separate goals. |
| `world_challenge/layout.rs` | 261 |  | 69 | Seeded challenge layouts on the local height grid. |
| `world_challenge/wire.rs` | 135 |  | 190 | The HUD and actor packets of an in-world challenge. |

## world_events

| Module | Lines | Hub | Tests | Purpose |
|---|---:|---|---:|---|
| `world_events/schedule.rs` | 835 |  | 23 | T462: world events, part 3. |

## Elsewhere

- `src/restoration/`: 92 restoration pieces (client behaviour recovered piece by piece).
- `prototype/osfr-tools/tests/`: 719 test files; `tests/spine_rules.rs` holds the hub line budgets.
- `prototype/osfr-tools/data/content/` and `data/release/`: the gameplay content the gateway loads.
- `scripts/`: harness, release, audit and data tools (`run-local-baseline.py`, `lua_bridge.py`, `asset_delivery.py`).
- `notes/Native Map/`: the decoded client functions; `notes/Research/` and `notes/Design/`: evidence and design references (snapshots; verify against the code).
