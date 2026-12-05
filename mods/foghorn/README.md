# Foghorn (`foghorn`)

Not in the original game. A gameplay mod, unticked by default (Mods screen, category Gameplay). The engine side is
`game/src/foghorn.rs`; it runs only while a ticked mod supplies `data/foghorn.json`.

A **Foghorn** is a bow-mounted sonic weapon on the same slot type as the Nova cannon (`Non-Selectable Special Mount`). That
mount cannot be swapped in outfitting (the Nova itself cannot), so the mod adds the gun to a few ships' loadouts instead of
offering it as a buyable option. It uses the Nova mortar's turret model and fires several thin bright ring outlines (amber for Low, cyan for High) that travel
from the bow to max range, with a short muzzle pulse, the retail gravity-charge fire sound, and a scaled etherium-shock impact.

- **Ships:** Navy Man-O-War and Frigate, Pirate Galleon and Barque, Procyon Man-O-War and Frigate. Each gets a new bow mount;
  existing guns, including the StarHammer and IceFist Novas, are left alone.
- **Low frequency** (default, amber): a wide mid-range cone of large, slower rings (range 200). Heavier hull damage, a visible
  knockback along the wave, and a temporary slow (the energy-net speed factor).
- **High frequency** (cyan): a narrower, longer cone of faster rings (range 280). Lighter hull damage, much stronger sail (cloth)
  damage, and a gunner stun that makes every gun on the target reload more slowly.
- Switch with the **Horn** plate beside the command bar, or press **H** (rebindable as "Foghorn Frequency (mods)" in Controls;
  it does not use T or the saw toggle's Y). Computer ships, and a human's secondaries, pick High when the target is farther than
  `ai_high_beyond`, otherwise Low.
- One wave hits a hull once, hostile ships only. The wave is not a lobbed shell: click the Foghorn bank, click an enemy, or use
  panic fire, as with any other direct-fire gun.

All numbers are provisional and live in `data/foghorn.json`. See docs/modding.md ("Foghorn sonic weapon").

