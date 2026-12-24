# The Big Nap

Six new foes for beginners and strong players, five quests, four items and a battle for one to four.
Old Rumblesnore the yeti cannot sleep: tire him out, and stop hitting him when he nods off.
Everything here is new content by this project, not part of the original game. The pack has no pictures
or sounds of its own; it names those that the client already has, by number.

- **Edit the JSON files by hand.** The program that wrote the first version is not in the repository.
- Numbers: texts 7070000 to 7079999, foes, items and the battle 3515000 to 3517999, quests 4105000 to
  4105999, people and bodies 9790060000 to 9790069999.
- In the world +x is north and +z is east.
- Check it after every change, from the root of the repository:

```
python3 scripts/foes_pack_check.py packs/plus-foes-big-nap --client <folder of the game client>
```
