#!/usr/bin/env python3
"""Compare the LCD-off periods -- the white flashes -- tick for tick.

Pokemon turns the LCD off while it builds a map, and a DMG's panel is blank for
as long as it stays off.  The per-frame hashes cannot see any of that: they are
taken inside the game's v-blank handler, which does not run with the LCD off.
So the flashes are compared here instead, as the intervals between the writes
that clear and set LCDC bit 7.

SameBoy runs a boot ROM and rs-pokegb does not, so the two streams start a fixed
distance apart; only that offset is allowed to differ.
"""
import sys

TICK = 2_000_000  # the APU tick both streams are stamped in, per second


def read(path):
    out = []
    for line in open(path):
        tick, on = line.split()
        out.append((int(tick), int(on)))
    return out


sb, pg = read(sys.argv[1]), read(sys.argv[2])
# Drop whatever SameBoy's boot ROM does before the game gets the LCD -- one
# transition, in every run measured so far.  Aligning by *length* alone, which is
# what this did, meant the count check below could never fire in the direction
# that matters: rs-pokegb emitting fewer transitions simply trimmed more off
# SameBoy's front and every survivor then agreed.  Emitting none at all reported
# "no LCD transitions in either run" and passed.  So the prefix is bounded.
PREFIX = 4
prefix = len(sb) - len(pg)
if not 0 <= prefix <= PREFIX:
    print(f"different number of transitions: SameBoy {len(sb)}, rs-pokegb {len(pg)}")
    sys.exit(1)
sb = sb[prefix:]

if not sb:
    print("no LCD transitions in either run -- Pokemon turns the LCD off to "
          "build a map, so this is a broken tape rather than a clean one")
    sys.exit(1)

base = sb[0][0] - pg[0][0]
bad = [(i, s, p) for i, (s, p) in enumerate(zip(sb, pg))
       if s[1] != p[1] or s[0] - p[0] != base]
off = [(sb[i][0], sb[i + 1][0] - sb[i][0])
       for i in range(len(sb) - 1) if sb[i][1] == 0 and sb[i + 1][1] == 1]

print(f"{len(pg) - len(bad)} of the {len(pg)} LCD on/off transitions land on the "
      f"same tick, {len(off)} complete off periods")
for tick, span in off:
    print(f"   blank for {span * 2 / 70224:5.2f} frames  ({span * 2 / 4194304 * 1000:6.1f} ms)")
for i, s, p in bad[:10]:
    print(f"   transition {i} differs: SameBoy {s}, rs-pokegb {p} (offset {base})")

sys.exit(1 if bad else 0)
