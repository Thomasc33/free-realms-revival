---
title: Card duels between two players
updated: 2026-12-24
status: match tables tested with a stand-in game; only the script reader of the rules engine exists, so no match can start
---

# Card duels between two players

What the client does and why the server must run the rules: [[Research/TCG Player Matches]]. (R) marks a reconstruction.

## What is written
- `card_match/wire.rs`: the match messages both ways. Lists are bounded; of what a window writes only the match, deck and button are used.
- `card_match.rs`: tables, seats, clocks. `Matches` knows no rules; it asks a `Rules` for a `Game` and gets each seat's messages apart.
- `osfr_gateway/card_matches.rs`: says who sits behind a window. Name, decks, friends, ignores and age come from the server.

| Step | How |
|---|---|
| Meet | "Two-Player" makes a match that others see and join. Friends only: only friends are sent it. |
| Invite | A match one player alone sees; joining accepts it, declining removes it. Written, but nothing in the game calls it yet. |
| Deck | Named by the window, taken from the server's copy, checked when chosen, when ready and at the start. |
| Start | Both ready. The server draws who goes first. |
| Clock | 30 minutes each if timed, only while the game waits for that player (as the original). |
| No action | Lost after 5 minutes (R), warned two minutes before (as the original). |
| Lost line | 3 minutes in all per match (R), then lost. Coming back needs an engine that can send the running game. |
| Leaving, giving up | Loses. |
| Both out of time | Nobody wins. |
| Prize | None: the client names none for a plain match. |
| Under 16 | An account marked `underage` sees no match and cannot make, join, invite or be invited. |

## The rules engine
**Decided 2026-12-24.** In a match between PC clients the original scripts are the only rules, because both clients run them. The phone's
engine, which reads the printed texts, stays the phone's own for its games against the computer. The two are not mixed: engines that must
agree on every card would fall out of step.

**Where.** `card_rules` in `osfr-tools`; `card_rules/script.rs` reads the scripts, the rest is not written yet.

**What it reads.** The client's own scripts (`tcg/data/archetypes`), not the printed texts. Reasons:
- the PC window runs those scripts itself and falls out of step unless the server sends its draws, reveals and synch points in the
  order the scripts ask for them;
- a printed text says what a card does, not in which steps;
- the amount is bounded. Estimated by finding class numbers in the unpacked scripts: all 1,391 cards use about 48 script classes, the
  starter deck about 33, the sold packs about 41. To them come about 32 commands and 25 kinds of state.

**Trust.** The server works out hidden cards and results itself. What a client reports and the server can work out is compared; if they differ
the match ends with a clear message.

**First proof, before anything larger.** Two PC clients in one match get their first hands and pass turns.

**Phone against PC** is not planned. It would need: the phone playing by the script engine instead of its own; the server sending the phone
only its own view (never the running duel, which holds both hands and the seed); the phone's moves as messages the server checks; and
the same tables, clocks and age rules.

**Which cards first.** A duel is honest when every card in both decks works, not a share of all cards. So, in order:
1. the 15 starter cards: every player has that deck;
2. the four sold decks (items 68946 to 68949, 20 different cards each);
3. the packs: 212 cards of series 1 and 137 of series 2;
4. prize cards.

A card counts as working when every node of its scripts is known. Any other card is refused by name when the deck is chosen, and again
when the game starts. Nothing is guessed and nothing is skipped silently.

**Open.** A server without a client folder has no scripts. They are game files and cannot be put in this repository, so the host must
point the server at a client, as with other client data, or there are no matches there.
