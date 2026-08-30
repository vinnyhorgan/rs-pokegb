#!/usr/bin/env python3
"""Diff the cycle-stamped APU event streams of SameBoy and rs-pokegb.

Every line is `<kind> <2MHz tick> <a> <b>`:
  S  a channel's DAC input changed        W  the CPU wrote an APU register
  Q  the sweep unit rewrote channel 1's frequency
  N  the inputs to NR43's LFSR glitch, plus the LFSR itself

SameBoy has run its boot ROM, so its stream starts earlier; the two are aligned
on the first twelve events that agree in kind, value and relative timing.
"""
import sys, collections

sbf, pgf = sys.argv[1], sys.argv[2]


def load(fn):
    e = [(int(p[1]), p[0], p[2], p[3]) for p in (l.split() for l in open(fn))]
    e.sort(key=lambda x: x[0])
    return e


sb, pg = load(sbf), load(pgf)
key = lambda e: (e[1], e[2], e[3])
K = 12
i0 = next(i for i in range(len(sb) - K)
          if all(key(sb[i + j]) == key(pg[j]) and sb[i + j][0] - sb[i][0] == pg[j][0] - pg[0][0]
                 for j in range(K)))
off = sb[i0][0] - sb[i0][0] + sb[i0][0] - pg[0][0]
sb = sb[i0:]
print(f"aligned after {i0} SameBoy boot events; {len(sb)} SameBoy / {len(pg)} rs-pokegb events")

n = min(len(sb), len(pg))
# The two runs end at different instructions, so one stream outrunning the other
# by a percent or two is expected.  One being a fraction of the other is a stream
# that stopped, and comparing only the overlap of that used to report "13 of the
# 13 overlapping events are identical" and exit 0.
if n < 0.9 * max(len(sb), len(pg)):
    print(f"one stream stopped early: {len(sb)} SameBoy / {len(pg)} rs-pokegb events")
    sys.exit(1)
dt = collections.Counter()
early = 0
kindbad = None
for i in range(n):
    if key(sb[i]) != key(pg[i]):
        kindbad = i
        break
    dt[sb[i][0] - off - pg[i][0]] += 1
    if sb[i][0] - off - pg[i][0] == -1 and key(pg[i]) == ('S', '0', '0'):
        early += 1

compared = kindbad if kindbad is not None else n
print(f"{compared} of the {n} overlapping events are identical in kind, channel and value")
# SameBoy applies a whole GB_apu_run block's worth of sweep in one step and
# stamps the mute it causes with the block's first cycle, so an overflow that
# lands on the second cycle of a two-cycle block reads one tick early.  There is
# no tick for rs-pokegb to agree on there: it runs the sweep a cycle at a time.
quantised = early
print(f"{dt[0]} of those land on the same APU tick; other deltas {[(k, v) for k, v in dt.items() if k]}")
if quantised:
    print(f"   ({quantised} one tick early, inside SameBoy's per-block sweep step)")
if kindbad is not None:
    print("first event that differs:")
    for j in range(max(0, compared - 4), min(n, compared + 4)):
        mark = "  <<<" if j == compared else ""
        print(f"   sb {sb[j][0]-off} {sb[j][1:]}   pg {pg[j][0]} {pg[j][1:]}{mark}")
else:
    bad = [(i, sb[i][0] - off, pg[i][0], key(pg[i])) for i in range(n)
           if sb[i][0] - off != pg[i][0]
           and not (sb[i][0] - off - pg[i][0] == -1 and key(pg[i]) == ('S', '0', '0'))]
    for b in bad:
        print("   tick differs:", b)

sys.exit(1 if kindbad is not None or dt[0] + quantised != compared else 0)
