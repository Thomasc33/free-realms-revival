---
type: design
updated: 2026-12-24
status: CHECKED IN DATA, NOT PLAYED
---
# The story of Free Realms, as it was

For somebody who played it as a child. Marks: **[G]** the game says it (our quest data or text recorded from the client),
**[W]** a fan wiki says it, **[?]** our own guess. Sources are at the end.

## Yes, there was one

**Long ago.** All peoples of Sacred Grove lived in harmony under the Gleam Council. Some members decided people should be
told how to live, and formed the secret **Gloam Council**. They built a machine that bound all magic, and with it
everybody's joy: people went on working, with empty eyes. A few unnamed heroes broke it, knowing they would not come
back. The blast (the Unbinding) wiped the land clean. Elves hid behind the crystal barrier, dwarves dug in, humans sailed
away, pixies went into caves. Much later the pixie queen **Ayani** came up, saw nothing left, and cried; plants grew where
her tears fell. She was buried at the Lake of Tears. From her grave grew the **World Tree**, with the **Heartseed** below
it. [W, from the eight wall paintings in the Memorial Caverns]

**The royal family.** Two sisters: **Queen Valerian** in Sanctuary, and **Princess Lavender**, who was sent away, took half
of the Heartseed to Briarwood and lives there under the name **Darkthorne**. [G: she says so herself] Everybody says
Darkthorne is the bad one. She is not.

## The main lines

1. **Chapter 1 (2009), 22 quests.** Geoffrey, the Queen's adviser, sends you to find out about Darkthorne: missing
   healers, bandits, old records, a lost caravan with a small wooden box. The box held a poisonous flower. Geoffrey had
   poisoned the old King and Queen, is now poisoning Valerian, and blames Lavender. You bring Darkthorne's antidote and
   fight Geoffrey and his guards in the throne room. Both sisters live, and you become an honorary royal guard. [G] The
   client's text has no "Chapter 2" anywhere. [G]
2. **The Gloam come back (2012).** They overrun **Shrouded Glade**. You help the druids and the stranded biker dwarves, then
   beat General Drahk and free Arch Druid Camellia. The dwarf leader Gus Geargrinder gives his life. [G, W]
3. **The Skullz (2012).** While the good bikers (the Freewheelers) were away helping, the **Skullz** gang took their home in
   Sunstone Valley. You regroup the bikers, win a race, clear the Rumbledome and beat the gang's boss, **Zandro
   Rageracer**. He too was under the Gloam's spell. [G, W]
4. **The Hero's Journal (2013), the beginning most late players saw.** Darkthorne trains you in the Briarwood Caverns. The
   **Gloam Overlord** attacks. She throws you to safety at Farnum's Farm, and seals him away, but he calls out that he has the
   Heartseed. You save the farm, free Cobblestone Village from Mac's hooligans, and tell the Queen: *the Briarheart half
   of the Heartseed is gone.* [G, W]
5. **Its chapters (2013).** Bixies and the necromancer Necronomicus in the Wilds; a kraken and ghost ninjas at Seaside; a
   harpy dressed up as the "Bugawug Queen", charming Wugachug through its soda. Behind each stands the Gloam. [G, W]

**Beside it.** Every job has its own small line, some with a real plot: the blacksmith Red Stonehammer's runaway apprentice
Jarvus, the ninja clan and the Shadow Talon, the missing Realmkeepers of the card players. The year had its feasts
(Halloween, Snow Days, hearts, eggs, summer camp and more); those are fun, not chapters. [G]

## How it ended

It did not. The servers closed on 31 March 2014. **Never told:** where the stolen half of the Heartseed is, whether the seal
on the Overlord holds, what became of Darkthorne after it, and who the heroes of the Unbinding were. [? that nothing more
exists: we found nothing in the client text or on the wiki pages we read]

A knot in the original: Chapter 1 (Geoffrey as villain) and the 2013 beginning were never joined. Which comes first is not
said. [?]

## What works on our server today

Checked in the data on 24 December 2026 (base `b0b6122c`), not by playing: 1,135 of 1,239 regional quests are switched on.

| Part | State |
|---|---|
| Opening, Darkthorne to the Queen | **Playable.** 17 stages, all with goals |
| Chapter 1, quests 1 to 19 | **On**, up to "One Last Favor" |
| Chapter 1, the last three (graves, betrayal, Geoffrey) | **Hollow.** Switched off, no goals. The story stops just before its climax |
| Shrouded Glade invasion | **Missing.** None of its quests is in our data |
| The Skullz | **Missing as a story.** Only "Aiding our Allies" (a talk) and side quests such as "Under Pressure" are there |
| Seaside invasion, Bugawug Queen, Necronomicus story | **Missing** as quest lines; several of the dungeons themselves exist |
| Job lines | **Mostly on.** 556 quests carry a job; Pet Trainer is the weakest (its trick quests are off) |
| Feasts | **On by the calendar:** 12 events, 85 quests tied to one |

"On" means offered, with goals the server can count. 171 of these are only one conversation, as many errands were.

## Sources

- Our notes, from the client's text and videos: `notes/Build Guides/Content/Jobs/Adventurer.md` (parts A, D, E) and the
  `NPCs - ...` pages for Sanctuary, Briarwood, Shrouded Glade, Sunstone Valley, Seaside, Wugachug and Highroad Junction.
- Our data: `prototype/osfr-tools/data/content/quests/*.json`, `data/release/opening.json`, `event_calendar.json`.
- Allakhazam's Free Realms wiki (everquest.allakhazam.com/wiki): *Timeline (FR)*, *Cataclysm (FR)*, *Sacred Grove*, *The
  Last Best Hope*, *Off to the Queen*, *The Alchemy of Betrayal*, *The Queen's Last Hope*, *This Glade is Ours!*, *Zandro
  Rageracer*. Read on 24 December 2026.
