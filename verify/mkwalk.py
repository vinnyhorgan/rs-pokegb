#!/usr/bin/env python3
"""Generate walk.txt, the input tape that actually plays the game.

The tape is written here rather than by hand because every step is a tile
count, and a tile is 16 frames: `walk(t, 'R', 4)` holds right long enough for
four tiles and hands back the next free frame.  Coordinates come from the
harness itself -- `PG_DUMP=<frames>` prints each screen as shade digits with
`map`, `y` and `x` in the footer, which is how the route below was found.

Why it matters: the older tape (input.txt) is one Start press and 165 A
presses, which never leaves the bedroom.  That is enough to reach the intro,
the name entry and a couple of menus, and nothing else -- in particular it
never once fades the screen to black, so it cannot see a wrong blank frame at
the start of an LCD-off flash.  This tape walks through five warps and Oak's
cutscene, and it does catch that (verify/README.md has the numbers).

    verify/mkwalk.py > verify/walk.txt
"""

ev = []


def press(f, keys, hold=7):
    ev.append((f, keys))
    ev.append((f + hold, '.'))
    return f + hold + 8


def walk(f, d, tiles):
    """hold a direction for `tiles` tiles; returns the next free frame"""
    ev.append((f, d))
    ev.append((f + 16 * tiles + 2, '.'))
    return f + 16 * tiles + 18


press(1298, 'S')                                    # past the title screen
for f in range(1418, 5200, 14):                     # Oak's speech and the names
    press(f, 'A', 7)

t = 5240
t = walk(t, 'R', 2)                                 # bedroom (3,6) -> (5,6)
t = walk(t, 'U', 5)                                 # -> (5,1)
t = walk(t, 'R', 2)                                 # the stairs -> REDS_HOUSE_1F

t += 60
t = walk(t, 'D', 5)                                 # (7,1) -> (7,6)
t = walk(t, 'L', 4)                                 # -> (3,6)
t = walk(t, 'D', 1)                                 # onto the door mat
t = walk(t, 'D', 1)                                 # off it -> PALLET_TOWN

t += 40
t = walk(t, 'R', 8)                                 # (5,6) -> (13,6)
t = walk(t, 'U', 1)                                 # Blue's front door -> BLUES_HOUSE
t += 60
t = walk(t, 'D', 1)                                 # back out -> PALLET_TOWN

t += 60
t = walk(t, 'L', 4)                                 # off the doorstep, or we walk
t = walk(t, 'U', 8)                                 # straight back in
t = walk(t, 'R', 1)                                 # the gap in the trees
t = walk(t, 'U', 10)                                # leaving town brings Oak running
for f in range(t, t + 1400, 14):                    # his speech, and the walk to
    press(f, 'A', 7)                                # OAKS_LAB behind him
t += 1400

ev.sort()
print('\n'.join(f'{a} {b}' for a, b in ev))
