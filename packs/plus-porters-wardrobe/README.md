# The Night Porter's Wardrobe

A cap and a long cape for all four bodies. `source/porter.py` makes the shapes and the pictures, and
`tools/fr-models` turns them into the game's files.

- The cape takes slot 6, the one for capes, so that it never replaces a shirt. Seven jobs have no such
  slot and cannot wear it: Postman, Miner, Blacksmith, Chef, Fisherman, Kart Driver and Demo Derby
  Driver. The item's text says so. Never change the slot: players own the cape.
- Known, and small: the collar cuts through long hair (seen on a human woman), and the Archer's quiver
  comes through the cape.
