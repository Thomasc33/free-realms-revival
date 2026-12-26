# What works, and what is still missing

This page describes version 0.7.0. It was rewritten from the code and the test notes in December 2026. The [release notes](https://github.com/Thomasc33/free-realms-revival/releases) list what changed since. Known faults are in the [issues](https://github.com/Thomasc33/free-realms-revival/issues).

**How sure are we?** Three kinds of proof exist, and they are not equal:

- **Seen:** somebody watched it in the original game client.
- **Tested by a program:** automated tests or a scripted test player did it. Nobody has watched it.
- **(R):** a reconstruction. The original server is lost, so we made this rule from evidence and kept it easy to change.

Most quests and battles were tested by programs and never played to the end by a person. Some will be stuck. If you find one, [tell us](https://github.com/Thomasc33/free-realms-revival/issues) its name and the last step that worked.

## Not in this version

| What | Why |
|---|---|
| Duels between players, outside the card game | not built; four achievements wait for it |
| Leaderboards | not built |
| Farming on your own lot | not built; the farm plots out in the world start the Harvesting game |
| Treasure War, the second card game | closed |
| Racing Tutorial | its texts and track are not recovered |
| Pet Trainer job | the original removed it in December 2009 |
| "Tides of Change" (Seaside) and "A Brewing Darkness" (Wugachug) | planned for a later version |
| Card tournaments, and watching other people's card matches | not built |
| The game's own video button | shows an error; on Windows, press Win+G to record |
| About 50 of the 331 achievements | nothing in the game can count them yet |

## What works, area by area

### Quests and the world

1,195 of 1,296 quests are switched on, 87 of them only during a season or event. They run from the opening story to the job lines. In our data, no quest that is on waits for one that is off. There are 137 travel points in ten regions, and every person you can click has something to say. Many of those lines are new and ours (R).

**Rough:** "Take Me There" sometimes only turns your character. With 100 open quests you get no new ones until you finish one or give one up.

### Combat, dungeons and jobs

The six combat jobs work: Brawler, Archer, Medic, Ninja, Warrior and Wizard. There are 131 entrances to battles and dungeons. A scripted player who could not be hurt won all of them. That proves they can be finished, not that they are fair. When you win, an exit door opens near you. We have watched that in the first battle, three times out of three.

**Rough:** the balance rests on a simulator. In a full count in December 2026, a lone hero lost 29 battles and ran out of time in 10. Some battles have been made easier since. Levelling a combat job is slow once its quests are done.

### Groups, guilds, friends and trade

All of these work, mostly with scripted players. A group shares one battle. Real evenings with several people are the test we need most.

### Card game

Practice duels against Kai work and pay. Duels between two players are new. A whole match was seen in the client, but never with two real people. A host must open TCP port 17782 for it.

### Minigames

Mining, harvesting, cooking, forging, smelting, mail sorting, chess, checkers, soccer with computer players, kart racing, demolition derby, rhythm and spot-the-difference games can be played. So can fishing, with 47 kinds of fish in six places, and Pirate's Plunder.

**Rough:** Tower Defense has 44 games, and only ten have a recorded win. 17 quests need one of the others. Fishing and soccer give little experience.

### Pets, rides and houses

113 kinds of pets with care and tricks, and 92 rides. Everybody owns a first house, and 24 of 31 lots are open. You can decorate, hang pictures on the walls, name your house, lock it, visit others and use the house directory.

**Rough:** 143 pet items cannot be found anywhere yet. Seven lots stay closed, for example because we could not match them to a place.

### Shops and money

Everything is free, Station Cash and membership too. Most of the original shop items can be had for coins or Station Cash. Prices are often (R).

### Events

Events follow the real calendar. Every year (R):

| Event | Dates |
|---|---|
| Festival of Hearts | 1 February to 31 March |
| Saint Patrick's | 14 to 20 March |
| Spring Eggstravaganza | 28 March to 7 April |
| Birthday Bash | 28 April to 24 May |
| Summer Camp | 4 June to 6 September |
| World Cup | 11 June to 11 July |
| Seaside Summer Splash | 3 to 15 July |
| Super Spooktacular | 1 October to 12 November |
| Turkey Dance | 22 to 29 November |
| Snow Days | 1 December to 14 January |
| Child's Play Charity Drive | 6 to 31 December |
| 12 Days of Presents | 13 to 25 December |

An admin can start one at any time in their own world.

### Computers

Windows works best. Mac and Linux are experimental: the game itself runs in Wine there. We have played it on one Mac with an Apple chip. Nobody has told us yet that they played it on Linux or on a Mac with an Intel chip.

## How you can help

- **Play and report.** Use **Report a problem** in the launcher. The name of the place or quest and the last step that worked help most.
- **Play with a friend.** Groups, trade and card duels need two real people.
- **Remember.** Old videos, screenshots, price lists and dated memories show us how the original behaved. A vague memory with a date is still useful.
- **Write code or check data.** Start with the [README](README.md#working-on-the-code). For a large change, open an issue first.

Please do not send game files, anything you may not share, or other players' private details.
