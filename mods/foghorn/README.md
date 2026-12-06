# Foghorn (`foghorn`)

Not in the original game. A gameplay mod, unticked by default (Mods screen, category Gameplay). The engine side is
`game/src/foghorn.rs`; it runs only while a ticked mod supplies `data/foghorn.json`.

A **Foghorn** is a bow-mounted sonic weapon on the same slot type as the Nova cannon (`Non-Selectable Special Mount`). That
mount cannot be swapped in outfitting, so the mod does not edit the retail hulls. It adds five ships that `extends` those hulls
(same model, hit mesh, guns and cost) and fits the horn only on the copies. Each copy is listed on the fleet screen as
"Navy Frigate (Foghorn)" and the like, in that fleet type's Available Ships list, and a computer fleet can buy one. The turret
is a procedural brass horn on an iron turntable (a short riser, a quarter-turn elbow, a short tapering barrel and bell, and an upright tank on the turntable), not the Nova mortar model. It yaws with the hardpoint. On the Man-O-War copies it replaces the forward Nova or Star mortar. The barque replaces `Forward_Medmount` and the Procyon Frigate replaces `Forward_Heavymount`. The Navy Frigate replaces `Port_Medmount1` and `Starboard_Medmount1`. `scale` keeps it on the mount. A shot is four close ring outlines that travel as one
packet: the drawn radius swells and shrinks over the flight (widest near the middle, a few ship-widths), amber for Low and cyan for High, with a short
muzzle pulse at the bell mouth, a small scale kick on the horn, the retail gravity-charge fire sound, and a scaled etherium-shock
impact.

- **Ships:** Navy Man-O-War (Foghorn), Navy Frigate (Foghorn), Pirate Barque (Foghorn), Procyon Man-O-War (Foghorn), Procyon
  Frigate (Foghorn). The retail hulls of those names are unchanged, including any StarHammer or IceFist Nova they already carry.
- **Low frequency** (default, amber): a small mid-range packet (range 200, speed 85, drawn radius 7, hit radius 14). One hull roll of 32–48
  (about one medium cannon shot on wood; a medium cannon is about 30–48) and one sail roll of 8–14, plus the shove (knock 70: a drift of 70 units/s, about 35 units of coast, past a frigate's length) and a temporary slow.
- **High frequency** (cyan): a tighter, longer packet (range 280, speed 135, drawn radius 3.5, hit radius 8). A light hull roll of 6–12, one sail roll of 36–54, and a gunner stun that makes every gun on the target reload more slowly.
- Switch with the **Horn** plate beside the command bar, or press **H** (rebindable as "Foghorn Frequency (mods)" in Controls;
  it does not use T or the saw toggle's Y). Computer ships, and a human's secondaries, pick High when the target is farther than
  `ai_high_beyond`, otherwise Low.
- One packet hits a hull once, hostile ships only, when the disc (`hit_radius` at that point in the flight, plus the hull's radius, on the horizontal
  plane) overlaps that hull. `hull` and `cloth` are each one shell-style roll in hit points, landed on one section of that material, then scaled by the same difficulty factor as a cannon. Click the Foghorn bank, click an enemy, or use panic fire, as with any other direct-fire gun.

All numbers are provisional and live in `data/foghorn.json`. `peak_radius` is the widest drawn ring; `hit_radius` is the widest gameplay disc. `visual.horn` is the turret: `riser_height`, `riser_radius`, `elbow_radius`, `barrel_length`, `barrel_radius`,
`bell_radius`, `flange_count`, `tank_height`, `tank_radius`, `colour` (barrel and bell, `#B08D57`), `trim_colour` (base, bands and tank, `#3A3A3A`) and `flare` (the scale kick). `visual.muzzles` is the bell mouth in ship
axes; leave it out and it sits at the mouth (`elbow_radius + barrel_length` forward, `riser_height + elbow_radius` up).
`ships.<id>.replaces_hardpoints` chooses the parent mounts (`@mortar`, `@forward`, `@forward_center`, `@forward_pair`, or a hardpoint id). `else_hardpoints` is the fallback. `exclude_hardpoints` skips labels that contain a string, such as `2Deck`. `mount.pos` is an absolute ship-axes point; `pos` is an optional offset from the hardpoint. `scale` is the horn's size on that hull. A variant's
fleet cost is the parent's (`points` is inherited); set `points` on that ship's `ship.json` to charge more. See docs/modding.md
("Foghorn sonic weapon").
