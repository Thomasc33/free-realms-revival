# The Bare Hill

A small island with a bare hill and a good view, reached by the boat at Seaside. It is the first ground of our own:
`source/make.py` computes the hills, the shore, the collision and the ground pictures, and says who and what is there.

- The scene files are in Git, except the sixteen ground pictures for the small map. `packs/tools/build.py` makes those, the
  same bytes each time, and puts the whole pack into `packs/build`. The folder here is not the whole pack:
  play with the built one.
- After a change to the ground run `python packs/plus-area-bare-hill/source/make.py`, then `packs/tools/build.py --accept`.
- Seven piles of shells on the shore hold a sand dollar each and fill again after five minutes.
- Nothing grows on the hill yet; a story may plant something.

## Licence

The ground, its pictures, the list of who is there and the program that makes them are our own work for this project,
under the GNU Affero General Public License, version 3 or later, like the rest of the repository (`LICENSE`,
`NOTICE`). The trees, rocks, water, sounds, animals and the two ground textures are only named. They belong to Free
Realms and its owners, come from the player's own client and are not in the pack.
