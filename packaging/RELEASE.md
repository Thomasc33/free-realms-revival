# Version numbers

A release is `major.minor.patch`.

**A patch release never changes the save format.** Devices exchange their worlds, and `savesync` (`Version::plays`) lets a
server open every world saved with the same major and minor number, or lower ones. A server 0.6.0 therefore opens a world of
0.6.1, and nothing else stops it from doing so.

So everything in this list needs a new minor number:

- a new, renamed or removed field or file in `state/`, or another meaning of one;
- content that a save can name: new items, quests, jobs, houses, pets or cards. The older server would not know them;
- a change to the content files whose hashes the saves carry (`savesync/README.md`, "When the game content changes").

Before a patch release, compare it with the release before: `git diff <tag>.. -- prototype/osfr-tools` should show nothing
that the list names.

## Before a phone version

**The phone's plan and its server come from the same minor release that is public on desktop.** The plan is
`mobile/fetch/client.plan`: it pins the release whose content the phone downloads. The server is the one in
`prototype/osfr-tools` that is built into the app. A phone of another minor release refuses the PC's world, or the PC the
phone's, and a server with another release's content does not start.

1. See which release players get: the newest one on the Releases page that is no draft and no pre-release.
2. Build the phone from a branch that has that release's `prototype/osfr-tools` and `savesync`.
   `git diff <tag> -- prototype/osfr-tools savesync` shows only what the phone needs on top, and none of it changes the
   save format or the content.
3. Set `RELEASE` in `mobile/fetch/make_plan.py` to that tag, write the plan anew and commit both. Its line `release` names
   the tag.
4. Take a world from the released desktop version to the phone and back.
