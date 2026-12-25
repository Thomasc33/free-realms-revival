---
title: Card matches between two players
updated: 2026-12-24
status: a whole match with the starter deck was played in the original game through our gateway, to its end by points; the engine takes all 80 cards of the four sold decks and was held against 708 of the original's games with them
---

# Card matches between two players

How the card window (`tcg/FreeRealmsTCG.dll`) plays against a person. Every point is marked:
**read** (from the DLL's code or files), **guessed**, or **seen** (in the
running card window: the original DLL in a small host program under Wine, two of them against our server, or one playing
its own practice game, which runs the same engine in the server's part; where it says so, in the whole game).
Addresses are in the DLL with sha256 `3dc30737…f7036`. [[Research/TCG Client Protocol]] cites a copy with another hash
of the same size; every address of it that was looked up here fits. That note left open who resolves the rules; this one answers it.

## Who runs the rules
- **Read.** The client holds the whole rules engine, the one the original server used too. A game object has a flag
  "I am the server's copy" (`100da310`, byte +0x139), and about 60 functions behave differently by it.
- **Read.** In a match, a message from the server is applied to the client's own running game: `GameCommand_ActionPlayed`
  (`1010a610`), `_CardPlayed` (`1010c100`), `_CardSelected` (`1010c950`) and so on call the same methods as in practice.
- **Read.** The server's copy goes on by itself where the client's copy stops and waits for a word from the server:
  - `GameCommand_DrawCards` 68: built in `101aede0`. The owner gets it with the cards' identities, the others get another one;
  - `_IntroduceCard` 56 (`100fbf50`) and `_RevealCards` 128 (`101c3610`): who a hidden card is, when it becomes known;
  - `_SynchPoint` 73: "go on", sent by the states for introducing (`10147a20`), discarding (`100b1780`), revealing (`101c3610`),
    battle (`10432540`) and scoring (`104ef7a0`), and by `101b4e10` and `101b6650`;
  - `_ValueList` 320 (`101a1da0`, pick lists) and `_StateSpecificMessage` 63 (draws `100b9ba0` and `1044f200`, random targets
    `10133cb0`, cloning `1006d630`, top cards `10125f90`, passing `100b7de0`, battle `10432540`, scoring `104ef7a0`).
- **Read.** A synch point carries values, but the function that would compare them (`100efcb0`) is empty in this build. A
  client falls out of step when a message does not fit the state it is in (`100e06d0`, `GameCommand_OutOfSync` 64).
- **Read, so: the server must run the rules.** A player's client cannot be the host: it would have to know both decks.
- **Read.** Because the client runs its own copy, the server must send these messages in exactly the order and number that the
  client's scripts ask for. A server that only knows the outcome of a card is not enough.

## The rules are data
- **Read.** `data/archetypes`: 1,391 card objects (class 90020), 2,948 actions (class 18) and 10,332 rules (class 5), each a
  zlib stream found through its index (id, packed size, size, offset; two header numbers come first). All of them unpack.
- **Read.** A rule is a tree of expressions, queries and action nodes (classes 25 to 53, 74 to 76, 366 to 381, 90012 to 90026).
  Its actions name command objects (178 to 472, 90029 to 90032: draw, move, discard, battle, chase, destroy, hunt...).
- **Read.** The machine that runs them has about 25 kinds of state: phase, play card, get target, multi-action, chained action,
  while, double pass, draw, discard, reveal, reshuffle, pick list, handle response, combat, hunt, score.

## Getting into a match
- **Read.** A match is a lobby group (`Match`, class 104) with a state, seats, decks and ready flags.
- **Read.** "Two-Player" (`104a63e0`): the window looks through the groups it knows for an open one with the same format. If there is
  one it sends `LobbyCommand_Join` 92 with role 2 and `MatchCommand_SelectDeck` 101; if not, it makes a match itself (`1043b820`
  sends `LobbyCommand_AddGroups` 94). So the server must list open matches.
- **Read.** The challenge dialog (`102d3960`) sends 101 (when the server's settings ask for the deck there) and
  `MatchCommand_SetReady` 99. The table's ready button (`10386920`) sends 99, and first 102 when a start position is to be chosen.
- **Read.** Server to client: `MatchCommand_SetMatchState` 124 (`10180010`; states from 4 up mean the match is running), 99, `_SetTimer` 295
  (`101808b0`), then `ZPMatchCommand_LaunchGame` 90008 (`104b3660`), which makes the client's empty game object.
- **Read.** Then `ZPGameCommand_SetupGame` 90007 (`1046fec0`): game, server and match ids, players and their order, accounts, a version that
  must be the client's (1314, `10104d90`; a wrong one is shown as an error), duration, game and play type.
- **Guessed.** The order after that: `GameCommand_SelectDeckForPlayer` 58 for each side, then `_ReadyForStartOfGame` 117.
- **Read.** Level of a match command: the three headers, the account, the match id (`1017d9d0`). Of a game command (`10109300`): the player,
  the game, a time stamp and a list of number pairs.

## The match object and the messages around it
- **Read.** The create dialog (`1043dda0`) fills one property set (class 23), each entry a key and a `ValueData` (class 22 v4, `10205150`:
  type, owner flag, value; types 1 yes/no, 2 number, 3 text, 6 numbers, 7 texts): 0xfa6 the maker's name, 0xfad password (always empty),
  0xfaa 1, 0xfa8 seats 2, 0xfa9 1, 0xfb0 the deck's id, 0xfa7 format 1, 0xfb1 timed, 0x273 minutes (30 or 0), 0xfac 1, 0xfa5 restrictions
  (3 always, 1 friends only, 4 guild only).
- **Read.** `Match` (`1017d540`): two headers, the `Lobby` fields, the game id. Lobby fields (`101558e0`): five optional property sets, the
  account lists of five roles (general, player, observer, moderator, staff), containing group, group, type (2 for a match, `1017d320`),
  optional deck, tournament round, sub-state. 0xfbd and 0xfc1 name the accounts in it (`101578b0`).
- **Read.** Before joining the client itself checks started, full, ignored, friends only, guild, invited (0xfdb), rating (`10150390`).
- **Read.** Refusals: `NetworkCommand_ErrorMsg` 107 v2 (`1018d5d0`, two headers): a text, or a number of the client's own sentences
  (0x18 full, 0x1f deck not received, 0x20 deck breaks the format or holds cards not owned).
- **Read.** `LobbyCommand_InfoEnumMessage` 296 (`10162f70`): a number and two values. 5 lost connection with minutes left, 0x1c rejoined,
  0x20 and 0x21 no action, two minutes left.
- **Read.** `SetupGame` is read in this order (`10115a60`, then `1046fb60`): level, game, game server, server, player count, player order,
  accounts, version, match, duration, game type, play type, format flag, game number, a map, league, match structure; three numbers and
  two maps. The level's player is the window's own player number, not its account (`100d98f0`).

## Clocks, giving up, lost lines
- **Read.** Total time (`100fe130`): the duration runs only for a player the game waits for; at its end that player is removed with loss 2.
- **Read.** No action (`100fdcd0`): warned two minutes before the limit, then removed with loss 2. The limit was a server setting: not known.
- **Read.** Giving up (`10102ef0`): 160 to the others and loss 1.
- **Read.** No text names a prize for a match outside events, tournaments and leagues.
- **Read.** `GameCommand_ConcedeGame` 160 gives up, `_RemovePlayer` 267 takes a player out, `_OfferDraw` 162 and
  `_AcceptDraw` 161, `_EndGame` 471 and `_GameOverReached` 383 end it.
- **Read.** A draw: 161 v2 (`10109d90`) with yes. The window asks only the answers it has heard (`10101f00`), so one is enough; it says that the
  game ended in a draw and shows its own end dialog (`104631f0`). The server uses it for every match nobody wins: turn 200, both clocks,
  a fault. In a turn of 500 choices whoever played more cards loses (267 to both windows); as many each is a draw.
  **Seen** in two card windows, on a test server that ended the match early: both said that the game had ended in a draw and offered "Exit".
- **Read.** The setup's duration and a "no action" time exist; the server's copy warns and then ends a player's time.
- **Read.** `GameCommand_SendSerializedGame` 262 (`101145e0`) gives a client the whole running game, for coming back after a lost line. It is
  packed and holds hidden cards as the server chooses to write them; its layout is not read yet.

## From setup to the first hand
- **Read.** The start state (`104f5fb0`) works through these steps by itself on every copy: wait until each player has a deck (`104f5410`);
  the avatars come into play; then the battle and hunt cards; then each player draws as many as the avatar says (key 91329: 6; 5 if it says nothing); then the choice to
  change the hand; then the first turn.
- **Read.** A deck (`104c2020`) makes one new card per entry, in the deck's order. Only the server's copy gives each its identity
  (`100da310`); a client's copy makes blanks. Its number is the player's number times
  1,000,000 plus that player's own counter, one up for every new element (`101a9190`, `101a9240`, `100f10e0`).
- **Read.** Every game message carries such counters (its list of number pairs) and a client takes them over before it acts on it
  (`10109130`). So the server can keep both copies' numbers equal.
- **Read.** 63 carries two values and the state, turn part and phase the server's copy is in (`10116200`). A client whose state
  does not take it makes a full report of its state machine and commands and stops there (`10103280`).
- **Read.** A message to all goes to every player and watcher as a copy (`100fcf50`); one about hidden cards goes to its owner, and another
  to everybody else (`100fba10`).
- **Read.** The order things are made in, and so their counters. Game (owner 0): rule card 1, the three columns 2 to 4 (`104662f0`). Each player
  (`104c1e60`, `104c7e90`, `101a4cd0`): player card 1, field 2, flip place 3, own area 4, draw pile 5, discard pile 6, hand 7, avatar's place 8.
  Then the decks, the avatars, the three hunt places (all the first player's) and the flip areas, the first player's first (`104f5fb0`).
  Players are 1 and 2 in the order they are added (`100f3880`).
- **Read.** 58 goes to both players with the deck's whole list (`100fe730`, `10441de0`), and the blanks are numbered in that order. Anyone reading the
  traffic of the original could tell the other's cards from their numbers. Our server sends the other player only blanks and shuffles which
  number is which card. (Guessed: the client's copy only counts the list, `104c2020`.)
- **Read.** `GameCommand_SelectDeckForPlayer` 58 (`101142e0`) names a player and carries a deck; the client gives that deck to that player
  through its own game (`104c2020` then fills it). A player number the client does not know stops it, so setup must come first.
- **Read.** After setup a client answers 117 `_ReadyForStartOfGame` (`10112700`, sent from `10466e90` and `1046cf00`).
- **Read.** A draw (`100b9ba0`, `1044f200`): the client stops until 63 `_StateSpecificMessage` tells it the card numbers, with a map
  {0: how many were asked, 1: whether the pile ran out}. The numbers say nothing about identities.
- **Read.** Passing (`100b7de0`): the client stops until 63 says whether the player in turn has something to play. Without
  a play the server's copy passes for that player ("auto-pass"). So the server must know every legal play, even to pass a turn.

- **Read.** 63 in full (`10116a60`): the game-command level, an optional first value, an optional second value, the state's number, the turn's number and
  part (`1011b730`), the phase (`1011b740`). For a draw the values are the map above and a list of element numbers; for a pass, yes/no as a
  number (has a play) and the turn's number. After the pass the machine is in the double-pass state.
- **Read.** 58 in full (`10114450`, `101143f0`): the game-command level, the deck's id as text, an optional deck object (`ZPDeck` 90002 v13, reader `10442580`,
  writer `10440e10`; under it `Deck` 46 v10, reader `10099a10`, writer `10098d30`). It is sent for each player once all decks are chosen.
- **Read.** The avatar also names the most cards in hand (key 91325: 8) and the draws of a turn (key 91326: 2). The choice to change the first hand is an
  action (`1007eff0`, number 0x16135); then the first player's turn begins (`10488530`).
- **Read.** The fixed cards (game 100008457, player 100008456, avatar 100008458, hunt and flip cards) carry no rules in their own three lists. The avatar's key 567
  names 59449344 and 62685184; key 569 of the game, player and avatar names 100008462. What drives a turn is there or in the code
  (`ZPTurn` `10489bb0`, `PhaseState` `1019fed0`, `ZPDoublePass` `1044da70`); neither has been read through.

## Seen: from setup through the turns
Each line was seen both in the practice game's own log and in two card windows against our server.
- **Clocks.** The number pairs of a game message's level (`10109490`) are the players' clocks, not the counters of new elements as said above.
- **Start.** After 117 from both windows: 58 for each player, to both (zeros for the other's list are accepted, the window only counts it); 56
  for each card dealt and one 63 per hand; then 63 with state 258, which opens "redraw or keep" for the first player, and after that
  player's answer the same for the second. The answer is 62: button (1 redraw, 2 keep), 0, 258. After a redraw 56 and 63 come again, with
  event 90421.
- **Hidden cards.** The original told both windows what every drawn card was (`1044f200`, `1046c2a0`). A window stops when a card in the active
  player's hand was never introduced (`10467890`, `10418e60`). Ours introduces the other player's cards as the fixed card 100008471, which has
  no actions or rules. (Read, not seen: 59 and 60 name the card again when it is played, `1010a610`, `1010c950`.)
- **A turn** starts with 56 and 63 for two cards (state 90025, part 90065, event 27), but not the match's first turn. With nothing played
  it is three "End"s. Each is 62: 1, the turn's number, 247. A relayed one that names another turn stops the window (`100d0810`).
- **Teams.** Setup's two maps are position and team by player number. The original's two-player games use position 1 for both, and teams 1 and 2
  (`104ab470`). With both maps empty the players share a team, and the window stops at the end because it finds no winner (`1046c760`, `10486300`).
- **The end.** 267 with loss 1 shows the other player "Victory!". "Exit" then leaves the match (93) and asks for the root group (92); the window
  stays on the old board until the server's 92 for that group opens the Welcome screen.
- **Watching.** A list entry has a hidden button for watching below "Play" (role 3 in the 92). A click right after the entry appears can hit it,
  so the server checks the role.

## Seen: playing cards
Seen in whole practice games of the original (27 of them, 24 December), and in two card windows against our server unless marked.
- **Choices go on as they came.** The window whose player chose works it out at once and sends 59 (a card or an ability, its target and its
  action), 60 (a picked card) or 62 (a button). The other window needs the same message. A yes or no (62, state 258) carries the turn's
  number; relayed with 0 it is ignored, and the window reports an error at the next play.
- **Face down.** A creature or trick put into the inventory is passed on as the fixed card 100008460 "Creature" with action 62435329. The other
  window shows a card's back and keeps the right count of coins. Events are put there in the open.
- **Chance to answer.** After events that a card in play or in hand may answer, 63 with state 90023 asks one player, then the other; a pass is 62 with
  that state. In battle the attacker is asked first.
- **Cards turned up** (a point, state 90028; the flips of a battle, 90027): 56, one 63 for each player, then 73 `SynchPoint` once. The window only
  keeps the cards until 73 comes (`104317d0`, `10116b50`). The element counters in 73 are dropped by this client.
- **End.** The match ends right after the twelfth point card has moved. (Tested against the practice games.)
- **Empty deck.** The discards become the deck as soon as the last card is taken (`10464600`). Our server deals those cards new numbers. (Not seen in a
  window yet.)
- **Who is asked first.** The player whose turn it is; in the tricks of a battle the attacker; for abilities after the flips each seat for its own; and
  from the flips to the end of the battle the defender (`104e7aa0`, `1044db60`). If either can answer, both are asked.
- **Tricks.** If a trick leaves fewer than two creatures in the battle, there are no more tricks, no flips and no abilities after them (`1044dfc0`).

## Seen: a match in the whole game
On 24 December a player in the original game on a launcher-like install (client in the world, "Play Card Games", "Two-Player Game", Starter Deck) met a
second card window logged in to the same gateway. Creatures, events, chases, hunts and points of both sides showed in both. The match ended by
points, 12 to 1 on turn 21, with "Victory!" in one window and "Good Game!" in the other; "Exit" led back to the lobby. Clicks came from a script.
- The card window logs in to the host and port in `host.svr` in the client's folder, which the launcher writes.
- The same way, two of the sold decks (68946 and 68947) met through the real gateway, which found the scripts in the client folder that
  `--client-locale` names. On turn 8 the whole game was ended from outside and started again. Its player entered the world and pressed "Go!" at the
  card lobby, and the match came back by itself: played over from the first turn in about half a minute, then the same board, points and coins as in the other
  window, with the question that was open ("Who should I destroy?"). It went on to its end, 12 to 1 on turn 20.

## Seen: coming back after a lost line
The server tells the window again all it was told, with that window's own choices among it, instead of 262. A window that was closed near
the end of a match came back to the board as it stood and reported no error.
- `LobbyCommand_SetFlag` 364 (`1016b030`) with 1 puts up "Please wait while you are reconnected", with 2 takes it down.
- The window sends its own choices again while it is told them. They must not count a second time.
- **Own "End"s need care.** While its player still has a move, the window asks "Are you sure?" and wants the same message twice (`101a7cd0`).
  When there is no move left and the avatar's property 91335 is set (the first part of the "Set" part), it presses "End" by itself (`101a85e0`), so
  that one must be left out. Every other choice is told once.

## Tested: the four sold decks against the original's own games
The original's rules played 708 different practice games with these decks (24 December). Ours goes the same way in 703 to the last message. The other five
are faults of the recordings: three never name the card of the last point, two hold a pick that the computer player only tried out. No card of the
four decks is refused.
- **Seen.** Two card windows against our server played two whole matches, so that each of the four decks was used once: 12 to 11 on turn 20 and 12 to 2
  on turn 16. No choice was refused, and cards were looked at on the way. Clicks came from a script.
- **Looking at cards** (`101c3610`): 56 for each card, 128 v2 with their numbers, then 73 with state 255. The cards stay where they are; a rule finds
  them as pile 9.
- **Questions about a hidden hand.** Three cards ask whether their owner holds a certain cheap creature, a fourth asks for a resource. The other
  window must come to the same answer, so one hidden card goes by a neutral name that fits (`reveal.rs`). That window learns "yes" and no more.
- **Answers to an event** (`104e7aa0`) are one list, made when it happens: the cards of the player asked first, then the other's, each in the order
  they came to the table. What a card does by itself is done in its turn. What a player may do counts if it can be done in its turn, and both
  players are asked if any did.
- **Asked first.** While a card's effect runs, its owner.
- **Destroying** (`1043aec0`) marks the creature before anything answers. Its own abilities still answer; being saved takes the mark away.
- **How long** (key 10 of an action): 0 is for good, also when the card it came from leaves. 6 ends when that card leaves; a keyword taken away with 6
  comes back then.
- **Order of cards** in a query: column by column, then each player's places; within a hand or pile the order they came in.

## Reading the scripts
- **Read, checked.** `src/card_rules/script.rs` holds the layouts of cards, actions, rules and every expression in them. The same
  layouts, tried in a script outside this repository, read all 1,391 cards, 2,948 actions and 10,332 rules to the last byte.
- **Read.** The scripts use 28 kinds of expression. The commonest at the top of a rule: a macro (2,783), "and" (1,855), an action (1,833),
  if-then (1,532), a target query (1,016). No rule is empty.

## Open
- The game and play type of a plain match.
- Cards beyond the starter and the four sold decks: `known.rs` accepts a card when every expression its scripts reach is one the engine plays, but
  only those decks' cards were held against the original.
- A match between two whole games.
