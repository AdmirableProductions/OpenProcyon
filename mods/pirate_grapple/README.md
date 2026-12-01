# Pirate arms and saws (`pirate_grapple`)

Not in the original game. A gameplay mod, unticked by default (Mods screen, category Gameplay). The engine side is
`game/src/arms.rs`; it runs only while a ticked mod supplies `data/arms.json`.

- **Arms** (Pirate Galleon, Barque, Assault Cutter, Gunboat, Fast Attack): when a hostile, boardable ship's hull comes
  within `grab.reach` (5 units) of an arm's grip point and the two ships move at most `grab.max_speed` (8 units/s) apart,
  the arm takes hold after `grab.time` (0.5 s). The hold is a grapple: it pulls the hulls together, snaps and is cancelled
  (the Grapple button's stop) like a harpoon's, and it does not use up a harpoon. While it holds, the
  ship can board: a computer captain boards by its usual roll, a player with the Board order. An arm holds one ship at a
  time; with no boarding started it lets go after `grab.hold` (25 s), and it grabs again only `grab.cooldown` (10 s) after
  any grip ends. Every pirate grabs on its own, yours too. While its arm can take hold of a ship, a **Grab** icon (the
  Grapple button art with "Grab") shows beside the right end of the command bar: click it, press **T** (rebindable as
  "Arm Grab (mods)" in Controls) or use the Grapple slot of the enemy's right-click menu to grab at once. With
  `grab.player_auto: false` your ships grab only that way. A hold keeps the hulls within the arm's reach (`grab.reach`
  from the claw to the hull), not a harpoon rope's length.
- **Saws** (Pirate Carrack, Schooner, Fast Attack): while a hostile hull is within `saw.reach` (2 units) of a saw, every
  `saw.bite` (0.5 s) it takes `saw.dps * saw.bite` (4) contact damage on its section nearest the saw, scaled by difficulty
  like a ram. Each saw cuts on its own: a ship with two saws in contact deals twice that. Each bite throws the game's own
  hit effect where the blade meets the hull: `Splintering_Wood` (the wood splinters a shell knocks off) on wooden hulls,
  `Metal_Sparks` on ironclads, `Rock_Chunks` on stone (`saw.fx` retunes or turns them off).
- An arm or saw stops working when its ship's section nearest it is destroyed. Ships on hold fire (or a Dummy stance) do neither.

With the **Enhanced look** also ticked, a grabbing arm stretches out to the point it holds on the other hull, opens its claw
on the way and shuts it on that point; it stays stretched onto the point while both ships move and turn, and swings back
to its idle sway when it lets go, the boarding ends or its section is destroyed. Saws spin at full speed while they cut.
Without it the grip shows as a line from the arm to the held point.

## Tuning

`data/arms.json`: top-level `grab` and `saw` are the defaults; each entry under `ships` (a ship class, or a model scene)
lists `arms` and `saws` as points `[x, y, z]` in the ship-model frame (x starboard, y bow, z up), mirrored to port unless
`"mirror": false`, and may override any `grab` or `saw` key for that ship alone. See docs/modding.md ("Pirate arms and saws").
