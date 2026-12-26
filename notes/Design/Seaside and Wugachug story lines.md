---
type: design
updated: 2026-12-24
status: BUILT ON BRANCH t3/next-stories, NOT IN 0.7.0
---
# "Tides of Change" and "A Brewing Darkness"

**State on 2026-12-25:** built on the branch `t3/next-stories`, not merged. The text below is the plan from before that; read the branch for
what was really made.

Two story lines the client has every text for and version 0.7.0 does not play. Four achievements wait for them (Tidal Power,
Let's Get Kraken, A Brewing Darkness, Bugawug Queen). Text ids are Global.Text; model and zone names are files in the client packs.

## Tides of Change (Seaside, ten quests)

Texts: offers, titles, summaries and endings 5100912 to 5100951, goals 5100952 to 5100992 and 5101404 to 5101418.

| Quest | What it needs | There already |
|---|---|---|
| Tides of Change; Meet Crabcake; History of the Dojo; Not the Ghosts You're Looking For | talks with Mayor Gilly, Seaspray, Crabcake, the Great Koodini, Kai | all five stand in Seaside |
| Know your Enemy | defeat Cray | battles 14006 and 14074 |
| Cleansing the Pearls | collect and purify pearls on the shore | quest pick-ups exist; the pearls' places are a guess (R) |
| Stemming the Tide | the King of Low Tide | a new battle beside Prince of Low Tide (14086) |
| Ghosts of the Past | defeat ghost ninjas | battle 14049, Stealthy Despoilers |
| Unwanted Guests | stop Orchid Eventide | her body `fairy_f_orchideventide`; the battle is missing |
| Defeat the Kraken | Nekark and his tentacles | the cave `ss_nekark_cave`, bodies `nekark_m` and five tentacles; the battle is missing |

Missing: three battles (King, Orchid Eventide, Nekark) and the pearl spots. No source gives counts, spots or how Nekark
fought, so all of that would be (R). The fan wiki notes that the level-20 world boss version was never finished.

## A Brewing Darkness (Wugachug, twelve quests)

Texts: titles, summaries and returns 5101356 to 5101403, goals from 5101426, hints 5101334 to 5101354, enemy moves
5101230 to 5101270.

- **There already:** Chugzy, Guard Thoomlug, General Wugashima, Raven and the Bugawug Queen as people; the dungeons Sweetwater
  Climb (14029) and Floren Forest (14037); bodies of the ninjawug bixie-riders and their general; Raven as `harpy_f_raven`
  (`harpy_f_ravenfinal` has only a material file).
- **Missing:** the Chug-a-Mug Challenge, following the Bixie Worker on foot (four steps), the barrels of Sour Sasparilla, the defence of the
  clearing, the mounted cavalry, Queen Raven's lair, and the Bugawug Queen's battle at Highroad Junction.

## Size and order

Both are well past two hours, because every new battle must be played in the real client. Order of worth:

1. Tides of Change, quests 1 to 5 and 6 to 8: data only, apart from the King's battle.
2. Orchid Eventide and Nekark: two battles, the second with a boss that does not move and tentacles that come back.
3. A Brewing Darkness: about twice the work of 1 and 2, since it needs four battles, one escort and one contest.

Ship a line only when its last quest can be finished; a story that stops in the middle is worse than none.
