# Foghorn (`foghorn`)

Not in the original game. A gameplay mod, unticked by default (Mods screen, category Gameplay). The engine side is
`game/src/foghorn.rs`; it runs only while a ticked mod supplies `data/foghorn.json`.

A **Foghorn** is a bow-mounted sonic weapon on the same slot type as the Nova cannon (`Non-Selectable Special Mount`). That
mount cannot be swapped in outfitting, so the mod does not edit the retail hulls. It adds six ships that `extends` those hulls
(same model, hit mesh, guns and cost) and fits the horn only on the copies. Each copy is listed on the fleet screen as
"Navy Frigate (Foghorn)" and the like, in that fleet type's Available Ships list, and a computer fleet can buy one. The turret
is a procedural brass horn on an iron turntable (a short riser under the middle of the barrel, a quarter-turn elbow, a tapering barrel and bell, and a drum behind the elbow), not the Nova mortar model. It yaws with the hardpoint. On the Man-O-War copies it replaces the forward Nova or Star mortar. The barque replaces `Forward_Medmount` and the Procyon Frigate replaces `Forward_Heavymount`, one centreline gun each. The Navy Frigate takes `@forward_center` when that hull has one, and otherwise `Port_Medmount1` and `Starboard_Medmount1`. The galleon removes `Port_Heavymount1` and `Starboard_Heavymount1` and sits a new centreline mount on the forecastle bow. `scale` keeps it on the mount. A shot is four staggered ring outlines that travel as one
packet: the radius swells and shrinks over the flight (widest near the middle), amber for Low and cyan for High, with a short
muzzle pulse at the bell mouth, a small scale kick on the horn, the retail gravity-charge fire sound, and a scaled etherium-shock
impact.

- **Ships:** Navy Man-O-War (Foghorn), Navy Frigate (Foghorn), Pirate Galleon (Foghorn), Pirate Barque (Foghorn), Procyon
  Man-O-War (Foghorn), Procyon Frigate (Foghorn). The retail hulls of those names are unchanged, including any StarHammer or
  IceFist Nova they already carry.
- **Low frequency** (default, amber): a wide mid-range packet (range 200, peak radius 48). Heavier hull damage, a hard
  shove (knock 70: a drift of 70 units/s, about 35 units of coast, past a frigate's length) and a temporary slow.
- **High frequency** (cyan): a tighter, longer packet (range 280, peak radius 18). Lighter hull damage, much stronger sail
  (cloth) damage, and a gunner stun that makes every gun on the target reload more slowly.
- Switch with the **Horn** plate beside the command bar, or press **H** (rebindable as "Foghorn Frequency (mods)" in Controls;
  it does not use T or the saw toggle's Y). Computer ships, and a human's secondaries, pick High when the target is farther than
  `ai_high_beyond`, otherwise Low.
- One packet hits a hull once, hostile ships only, when the disc (current radius plus the hull's radius, on the horizontal
  plane) overlaps that hull. Click the Foghorn bank, click an enemy, or use panic fire, as with any other direct-fire gun.

All numbers are provisional and live in `data/foghorn.json`. `low.peak_radius` and `high.peak_radius` are the widest the rings
get. `visual.horn` is the diaphone: `riser_height`, `riser_radius`, `elbow_radius`, `barrel_length`, `barrel_radius`,
`bell_radius`, `flange_count`, `housing_length`, `housing_radius`, `colour` (barrel and bell, `#B08D57`), `trim_colour` (base, bands and drum, `#3A3A3A`) and `flare` (the scale kick). `visual.muzzles` is the bell mouth in ship
axes; leave it out and it sits at the mouth (`elbow_radius + barrel_length` forward, `riser_height + elbow_radius` up).
`ships.<id>.replaces_hardpoints` chooses the parent mounts (`@mortar`, `@forward`, `@forward_center`, `@forward_pair`, or a hardpoint id). `else_hardpoints` is the fallback. `exclude_hardpoints` skips labels that contain a string, such as `2Deck`. `mount.pos` is an absolute ship-axes point; `pos` is an optional offset from the hardpoint. `scale` is the horn's size on that hull. A variant's
fleet cost is the parent's (`points` is inherited); set `points` on that ship's `ship.json` to charge more. See docs/modding.md
("Foghorn sonic weapon").
