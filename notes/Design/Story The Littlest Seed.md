---
type: design
updated: 2026-12-24
status: ALL FIVE CHAPTERS ARE IN THE PACK, PLAYED BY A SCRIPT AGAINST THE SERVER; A SAMPLE SEEN IN THE REAL CLIENT (quests 1, 5, 29, 30 whole, most of 24, the ends of 4, 15 and 28, the fight of 101)
---
# The Littlest Seed

A second, optional storyline for the pack `plus-story-littlest-seed`. Everything here is invented by us, unless a line says
**[original]**. What the original says is in [[Story Original]].

## The idea on one page

**The loose end.** Darkthorne lost her half of the Heartseed, and nobody ever learned where it went. [original] We do not
answer that. We tell what happened to the **crumb** that broke off when it was carried away: one seed, the size of a pea,
that rolled down a hill, into a gutter, and into Sanctuary's Lost Property Office. The big half stays stolen.

**The trouble.** Things in Sacred Grove are losing their fun. A kart drives politely. A drum says "excuse me". Jokes stop
one word early. Nobody is hurt and nothing is broken; it is just all a little *tidier*, and there are small empty jars.

**Who does it.** Long ago the Gloam bound everybody's joy, and unnamed heroes set it free. [original] In our story a little
of it never found its way home: laughs without owners, half a song, one very good sneeze. The Gleam Council's night porter, a
wooden toy soldier called **Mister Hush**, was told to look after it. The last hero's note said *"Keep it safe"*. The note was
torn, and he never saw the other half. He has kept it safe ever since, in jars, on shelves, in order. When the Gloam came
back, he became afraid it would all be stolen again. So he has begun to collect the *rest*, before anybody can take it.

He is not wicked. He is the kindest person in the story and he is wrong. **Joy kept safe is not joy.**

**The tone.** Bright, silly, warm, with a small ache under it. Jokes come from character, never at somebody's cost. Nobody
dies, nobody is evil, and every fight is a cartoon scuffle.

**The end.** You find the other half of the note: *"...until somebody comes to fetch it. Then throw the doors open, you dear
old fusspot."* Mister Hush opens the doors. Every jar pops at once, on the loudest day Sacred Grove has had. He laughs, for
the first time, and it sounds like a door that needs oil. The seed is planted. It is still very small.

**The last line** leaves a door open. The seed, half asleep: *"There is another seed. A very old one. It hums, like me. And then it counts."*

### Eight characters

| Who | What | How they talk |
|---|---|---|
| **Tuppence Thimblewick** | Pixie, junior clerk of Lost Property; brave by accident | In forms and numbers. "That is a 12-B. I have been *waiting* for a 12-B." |
| **Sprig** | The littlest seed, hatched as a tiny floren | One word at first, one more each chapter, whole sentences at the end. Asks what everybody else is too polite to ask |
| **Murk** | A small gloamling who ran away, because he is afraid of the dark | Whispers, apologises to furniture, wants to be a night light |
| **Professor Dabney Quibble** | Old pixie scholar, always sure, always wrong | Lectures, with footnotes. "Footnote: I was right." |
| **Bogwin** | Chugawug poet whose rhymes never arrive | Verse that swerves at the last word. "My love is like a rose in bloom, she sweeps the kitchen with a... spoon." |
| **Nana Gasket** | Tiny retired racing champion with a very large engine | Everything is a race. "Good morning! First!" |
| **Mister Hush** | Wooden toy soldier, night porter of the Gleam Council; the trouble | Very polite, very quiet. "If it is not too much bother, I shall be taking the music now." |
| **D.** | A hero of the Unbinding, only ever a voice on a torn note, signed with a drawing of a duck | Teasing and fond. Which hero it was stays unknown, as in the original |

### The places

Sanctuary and the Memorial Caverns, Queensfields, the cultist woods near Merry Vale, Wildwood, Wugachug, Seaside, Snowhill,
Blackspore, and one new place: **the Gleam Council's Lost Property Room**, behind a waterfall (area lane). Until that exists,
chapter 4 plays in the Memorial Caverns under Sanctuary.

### Who stands where, and when

People come and go with the story, for each player on their own (`quest_gate` in the pack). Whoever gives a side quest stays,
so that it can still be done late.

| Who | Comes | Goes |
|---|---|---|
| Sprig, as a pea beside Tuppence | with the second goal of quest 1 | when quest 1 is finished; the hatched Sprig takes its place |
| Sprig in the office | after 1 | after 17; back after 23, gone after 29 |
| Murk in the caverns | after quest 4 | after 13, when he leaves for Blackspore; he is back after 22 |
| Bogwin in Wugachug *(form 4)* | after 7 | stays |
| Tuppence in Seaside *(form 4)* | after 9 | after 13 |
| Quibble in the caverns | from the start | after 12; back after 14 |
| Quibble in Snowhill | after 12 | after 14 |
| Murk in Blackspore | after 13 | after 22 |
| Mister Hush | after 17 | stays |
| Sprig in the caverns | after 17 | after 23 |
| Nana Gasket in Sanctuary *(form 4)* | after 25 | after 27 |
| Sprig in the rose garden below the castle | after 29 | stays |

Nobody stands in two places at once, but for three people whom late side quests need at home as well: Tuppence, Bogwin and Nana.
They have filled in form 4, 'Being in Two Places', and say so. `scripts/story_pack_check.py` holds the pack to that.

When the pack is taken off, a running quest waits and goes on once the pack is back; finished quests stay finished.

### Rules we keep

- **A new player can start at once**, level 1, without the opening or Chapter 1. Whoever played them gets more out of it.
- Darkthorne, the Queen, Geoffrey and the Overlord are at most mentioned. No quest settles anything about them.
- Original characters appear only in their own trade and say little. The story is carried by our own people.
- Nothing in the main line needs a second player, a membership, Station Cash or a high level.

## The plan

Giver, place, goal, reward and the joke or heart of each. **Goals in bold are ones the server credits today** (checked in
the code, see "Goals" below). Coins follow the original's small sums. "Potions", "firecrackers" and "cookies" are items the client
has. *(new)* means a reward another lane may add later; the
quest works without it. *(stand-in)* means a goal that waits for another lane: its row in the pack is marked STAND-IN, and
`scripts/story_pack_check.py --stand-ins` lists them all. The whole plan below is in the pack as data.

### Chapter 1: A Small Green Noise (Sanctuary)

| # | Quest | Giver | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| 1 | Lost Property, Found Loud | Tuppence, Sanctuary | **Pick up** 3 sprouting green crumbs, **talk** to the humming pea | 10 coins | The lost thing has filled in its own form. Under "owner" it wrote "?" |
| 2 | What Does It Eat? | Tuppence | **Talk** to Honey, **pick up** 4 drops of morning dew in Queensfields, bring them to Sprig | 12 coins | It eats dew, buttons and the word "no". Its first word is "More" |
| 3 | A Jar With Nothing In It | Tuppence | **Pick up** 5 empty jars in the streets, **talk** | 15 coins, firecrackers | Every jar is labelled in perfect handwriting: "Giggle, one, slightly used" |
| 4 | The Professor Is Certain | Tuppence | **Visit** 3 wall paintings in the Memorial Caverns, **answer** Quibble's quiz | 15 coins, energy potion | All his answers are wrong. The game accepts only the right one; he then claims it was his |
| 5 | Something Under the Stairs | Quibble | **Visit** the dark corner, **laugh** there, **talk** to Murk | 15 coins, health potion | The monster is afraid of *you*. The heart of the chapter: you make it safe by laughing first |
| 6 | The First Laugh | Murk | **Pick up** 3 stray letters, **talk** to Tuppence, **cheer**, **talk** to Sprig | 30 coins, firecrackers, a cookie | A jar pops. A very, very old giggle runs down the street. On its base: "Property of the Gleam Council. Do Not Enjoy." |

### Chapter 2: Things That Lost Their Fun (Wildwood, Wugachug, Seaside)

| # | Quest | Giver | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| 7 | The Kart That Said Please | Tuppence, Sanctuary | **Talk** to Nana in Wildwood, **finish** Wildwood Kart Racing | 30 coins | Her engine has no "vroom", only "after you" |
| 8 | A Rhyme for Orange | Nana Gasket | **Pick up** 5 blown-away verses in Wugachug, **answer** which word comes last | 20 coins | Hardly an answer rhymes. He loves every one of them |
| 9 | The Drum With Manners | Bogwin | **Win** Feeling the Beat at the easiest step | 25 coins | A chugawug concert in whispers, until you find the beat |
| 10 | Who's a Quiet Boy? *(can be skipped)* | Nana Gasket, after 9 | **Perform** the trick Speak with your dog | 25 coins, cookies | Her dog forgot how to bark. Yours shows him. Nothing waits for this quest |
| 11 | Somebody Swept Here | Tuppence, Seaside | **Visit** 2 very clean spots, **defeat** 6 Scavenger Swoopers | 30 coins, potions | The beach has been raked. All of it. The birds only want the shiny lids |
| 12 | Very Polite Letters | Tuppence, Seaside | **Pick up** 4 letters, **read** one with Tuppence | 35 coins, firecrackers | Somebody apologised in writing to everyone he took from. Signed "H." Sprig: "Sad. Not bad." |

### Chapter 3: The Night Porter (Snowhill, Blackspore, Briarwood)

| # | Quest | Giver | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| 13 | Cold Storage | Quibble, Snowhill | **Catch** 3 fish in the Wintery Basin, **talk** | 30 coins | A fish swallowed the key. Quibble says it is a Rare Metal Herring |
| 14 | Murk Goes First | Murk, Blackspore | **Visit** 4 dark places, **talk** | 35 coins, potions | He is scared at all four, and goes first at all four. You can be both |
| 15 | A Key Needs a Handle | Murk | **Win** an Artifact Hunt, **talk** to Nana in Wildwood, **bring** the key back to Murk | 30 coins | The handle is a very old spoon. She wants to add a horn |
| 16 | Please Haunt Quietly | Murk | **Defeat** 6 Ghost Dwarves near the old mine, **talk** | 40 coins, potions | They are furious because somebody asked them, nicely, to rattle less |
| 17 | Quibble Is Wrong on Purpose | Quibble, Memorial Caverns | **Win** a game of checkers, **talk** | 35 coins | He lets you win. He has known about the door for forty years, and was ashamed |
| 18 | Mister Hush Will See You Now | Sprig | **Knock** at the fifth painting, **talk** to Mister Hush and choose what to say | 50 coins | The turn. He offers tea. He asks, truly worried, whether you have kept your laugh somewhere safe |

### Chapter 4: The Room Behind the Rain (the new area; until then the Memorial Caverns)

| # | Quest | Giver | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| 19 | Do Knock | Mister Hush | **Listen** at 3 paintings: each goal is a noise (hihihi, half a song, the start of a sneeze) | 30 coins | Three rules: no running, no humming, no more than one biscuit |
| 20 | Inventory Day | Mister Hush | **Pick up** 6 fallen labels, **answer** where each belongs | 35 coins | "Sneeze, magnificent, 1." You work for him for a day and start to like him |
| 21 | Dust Has Opinions | Mister Hush | **Round up** 8 dust bunnies | 40 coins, potions | They only want to play, and he only ever came with a broom |
| 22 | The Wrong Jar | Sprig | **Follow** the stamping, **reassure** the tantrum *(stand-in for an invasion)* | 50 coins, potions | It was cross for so long because nobody asked why |
| 23 | A Light for Mister Hush | Murk | **Pick up** 3 lamp parts in Sanctuary, **talk** | 40 coins | Murk lights the room. Hush sees how long the shelves are, and that there are names on the jars |
| 24 | The Other Half | Tuppence | **Open** the oldest drawer, **read** the note, **talk** | 60 coins, firecrackers | The other half of the note was in Tuppence's own office, filed correctly by some clerk long before her |

### Chapter 5: The Loudest Day (everywhere)

| # | Quest | Giver | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| 25 | You Are All Invited | Mister Hush | **Talk** to four friends in four places | 40 coins | His first invitation reads "You need not come." You help him with the second |
| 26 | Somewhere to Put a Party | Nana Gasket, Sanctuary | **Use** the firecracker she gives you *(stand-in for a lantern in your own house)* | 40 coins | It is a test. Tests are allowed. She asked herself |
| 27 | Cake, Obviously | Bogwin, Sanctuary | **Pick up** 5 ingredients in Queensfields, **answer** how the cake's poem ends | 40 coins, cookies | It rhymes. All of it. He cries into the icing |
| 28 | The Big Quiet | Murk | **Cheer, clap, giggle and laugh** in four places *(stand-in for the world boss)* | 75 coins, firecrackers | All the silence of the shelves in one piece. Nobody can see it or hit it. You have to be loud at it |
| 29 | Throw the Doors Open | Mister Hush | **Read** him the note, **laugh**, **cheer** | 100 coins, title *(new)* | He laughs. It sounds like a door that needs oil |
| 30 | The Littlest Seed | Sprig | **Visit** the rose garden, plant Sprig, **talk** once more | Sprig as a pet *(new)*, 100 coins | You may visit. The door to the next story opens one finger wide |

### Ten side quests

| # | Quest | Giver, place | Goal | Reward | Joke or heart |
|---|---|---|---|---|---|
| A | The Quiet Fan Club | Tuppence, after 8 | **Defeat** 5 cultists in the woods near Merry Vale, **talk** | 25 coins, potions | They worship the silence and cannot stop talking about it |
| B | Form 12-B | Bogwin, Sanctuary | **Choose** the last word of his poem, **talk** | 10 coins, cookies | His form asks for "a word that rhymes with form 12-B" |
| C | One Left Sock | Tuppence, after 8 | **Talk** round four people in Sanctuary | 15 coins | Each has the other sock of the next person |
| D | Second Place, Finally | Nana Gasket, after 9 | **Place** in the top 4 of the Wildwood Demo Derby | 25 coins | She has never been second, and would like to know how it feels |
| E | The Politest Goalkeeper | Bogwin | **Play** a soccer match in Snowhill | 25 coins | He lets every ball in. It would be rude not to |
| F | A Hat for a Ghost | Murk, after 30 | **Pick up** 3 hat boxes, **choose** one | 20 coins, potion | The hat falls through him. He picks it up again. Eleven times |
| G | Quibble's Errata | Quibble, after 18 | **Visit** 4 places he described wrongly | 25 coins | "The Warpstone is a very large egg." He was so sure about that egg |
| H | Garden for a Crumb | Sprig, after J | **Win** Gardening 101 - Easy against the weeds | 25 coins | Sprig cheers for the weeds as well |
| I | Say It With Fish | Bogwin | **Catch** 2 fish at the Shallows, **answer** | 20 coins | A love poem to a fish. She says "blub blub". TWO blubs |
| J | Three Shy Jars *(daily)* | Mister Hush, after quest 30 | **Pick up** 3 jars that want to go home | 10 coins | He gives laughs back now, one each day, and says goodbye to all of them by name |

## Goals: what the server has

Read in `quest_engine.rs`, `content.rs` and the places in `gameplay/` that raise the events (base `b0b6122c`).

- **Usable now:** defeat (by kind, place, job), talk (with several lines and choices), deliver, collect item, pick up a quest-only
  thing, visit a position, reach a place, finish a minigame (also with score, time or placement), craft, gather, equip, use an item,
  use an ability, job level, do an emote at a place, win a dungeon, start a fight, free a captive, any one of several.
- **Not usable:** `visit_zone`. The type exists, but nothing on the server raises the event and no quest uses it. We use
  visit a position.
- **A pet trick** (quest 10) counts: a scripted player did it with the free starter dog. Only dogs have Speak, so the quest asks for a
  dog, and a player without one skips it: it stands last at its giver and nothing waits for it.
- **Fights in the woods are small private battles.** A click on a cultist, swooper or ghost dwarf opens a start card; Go leads
  to a clearing. A swooper or dwarf fight has three enemies, so a goal of six needs two wins, and the server changes an
  Adventurer into a Brawler by itself. The cultists' battle gives all five in one win, but refuses a player whose job
  cannot fight, so quest A's text says to change the job first.
- **A giver offers quests in the order of `quest_ids_given`.** Story quests stand first there, so that no side quest gets in
  front of the story. A giver offers only the first open quest, also after a no. So side quests go from easy to demanding: talks and
  pick-ups, then games, then fights, then the pet trick.
- **A minigame goal names its row of the Games window**, the title the client gives that window. Not every game has a row: derby 603
  has none, so quest D uses 39, Wildwood Demo Derby. Two rows are called "Gardening 101 - Medium" and each counts only for itself, so
  quest H uses the easy one. An open quest's kart race (631) stands in for its speedway's row.
- **An emote goal gives its command**, such as /laugh. The client's list is in `restoration/piece_093.rs`.
- **Not for a new player:** cooking, harvesting, mining and mail sorting ask for a job from a trainer first. The story uses
  races, music, fishing, tower defense, checkers, soccer and Artifact Hunt, which ask for none.
- **What the client shows.** After the reward the server opens the next open quest of the *giver* of the finished one, even when the
  player has ended it with somebody else, far away. So where a quest ends with another person, no other quest of its giver may
  open at that moment, and side quests wait a little longer than they need to; the checker tests this. (`quests_accepted` on the last
  person's row moves the offer to that person. We do not use it: while such a quest runs, a click on that person opens a menu, and
  its second entry does nothing until the quest is ready.) Sprig's quest H waits for Mister Hush's J, and F and J wait for the end of
  the story: nobody asks for a favour in the middle of the farewell. The pea is called "Humming Pea" until Tuppence names it. Directions: +x is north, +z is east.
- A quest's goals run **one after another**. Several pick-ups in a row must therefore be one goal with a number.

**New goals that would make it much better**, in this order:

1. **An emote towards one character**, any of several emotes (laugh, giggle, clap). Now it is one emote at one place.
2. **A conversation that remembers your answer**, so that a later line can refer to it.
3. **Place a thing in your house** (quest 26).
4. **Somebody walks with you** (Murk in quest 14). The server has this for one original quest only.
5. **Be there together**: a goal that counts when three players are in one place (chapter 5).
6. **By night or by day**, from the game clock (quest 14, side quest J).
