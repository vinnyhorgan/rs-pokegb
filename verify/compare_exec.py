#!/usr/bin/env python3
"""Find the first instruction at which SameBoy and rs-pokegb part.

Two modes, matching the two trace streams:

  compare_exec.py sb.blocks rs.blocks            SB_BLOCK / PG_BLOCK
      One FNV hash per 65536 instructions over the full record.  Reports the
      first block that differs; re-run both sides with the full trace gated to
      that block and come back with the other mode.

  compare_exec.py sb.exec rs.exec                SB_EXEC / PG_EXEC
      One line per instruction:
          dcycles pc opcode af bc de hl sp ime div ly mode
      Reports the first differing line with context either side.

Both streams start where the emulator starts, which is not the same place --
SameBoy runs the boot ROM and rs-pokegb does not -- so both modes anchor on the
first record whose PC matches --anchor (default 2024, the top of Pokemon's
v-blank handler; use 0100 when rs-pokegb is started from a handoff there).
"""
import sys

args = [a for a in sys.argv[1:] if not a.startswith('--')]
opts = dict(a[2:].split('=', 1) for a in sys.argv[1:] if a.startswith('--') and '=' in a)
sb, rs = args[0], args[1]
anchor = opts.get('anchor', '2024')
context = int(opts.get('context', 6))
# One side being deliberately shorter than the other -- deep.sh's `--rs-only N`
# runs rs-pokegb for a fraction of the movie against a full SameBoy hash -- is
# the one case where "rs-pokegb produced far fewer blocks" is not a fault.  The
# caller has to say so; the default is to treat it as one.
short_ok = '--short-ok' in sys.argv[1:]


def is_blocks(fn):
    with open(fn) as f:
        p = f.readline().split()
    return len(p) == 4 and len(p[2]) == 16


def load_blocks(fn):
    out = []
    for l in open(fn):
        p = l.split()
        if len(p) == 4:
            out.append((int(p[0]), int(p[1]), p[2], int(p[3])))
    return out


# Twelve fields, matching the `fprintf` in verify/sameboy.patch and the
# `writeln!` in verify/harness_tail.rs.  This said ten for a while, which is what
# the stream held before LY and the STAT mode were added to it -- and since the
# filter drops any line of the wrong width, both sides loaded as empty and the
# only mode that resolves a bad block to an instruction reported "anchor never
# reached" however identical the two runs were.
def load_exec(fn):
    out = []
    for l in open(fn):
        p = l.split()
        if len(p) == 12:
            out.append(p)
    return out


if is_blocks(sb):
    a, b = load_blocks(sb), load_blocks(rs)
    n = min(len(a), len(b))
    print(f"{len(a)} blocks from SameBoy, {len(b)} from rs-pokegb, "
          f"{n * 65536} instructions in common")
    for i in range(n):
        # the last block of a run is short; a short block that matches as far as
        # it goes is one side stopping, not a divergence
        if i == n - 1 and a[i][1] != b[i][1]:
            # ... but only if the two runs are about the same length.  One side
            # producing a fraction of the other's blocks is an emulator that
            # stopped, not a tape that ran out, and forgiving it printed
            # "identical over 5 full blocks" and exited 0.
            if not short_ok and n < 0.9 * max(len(a), len(b)):
                print(f"one side stopped early: {len(a)} blocks from SameBoy, "
                      f"{len(b)} from rs-pokegb")
                sys.exit(1)
            short = min(a[i][1], b[i][1])
            print(f"identical over {i} full blocks ({i * 65536} instructions), "
                  f"then one side ran out {short} into block {i}")
            sys.exit(0)
        if a[i][1:] != b[i][1:]:
            lo = i * 65536
            print(f"first differing block {i}: instructions {lo}..{lo + 65535}")
            print(f"  sb count {a[i][1]} hash {a[i][2]} cycles {a[i][3]}")
            print(f"  rs count {b[i][1]} hash {b[i][2]} cycles {b[i][3]}")
            sys.exit(1)
    if len(a) != len(b):
        print(f"identical over {n} blocks, then one side ran out")
        sys.exit(1)
    print(f"identical over all {n} blocks")
    sys.exit(0)

a, b = load_exec(sb), load_exec(rs)


def start(v):
    for i, r in enumerate(v):
        if r[1] == anchor:
            return i
    print(f"anchor {anchor} never reached", file=sys.stderr)
    sys.exit(2)


i0, j0 = start(a), start(b)
a, b = a[i0:], b[j0:]
n = min(len(a), len(b))
print(f"anchored at {anchor}: SameBoy record {i0}, rs-pokegb record {j0}; "
      f"{n} instructions in common")
head = "dcyc pc   op af   bc   de   hl   sp   i div  ly md"
for i in range(n):
    # the first record's delta spans the gap before the anchor, which the two
    # sides do not share
    if a[i] != b[i] and i:
        print(f"first mismatch {i} instructions after the anchor")
        print(f"        {head:52s}   {head}")
        for j in range(max(0, i - context), min(n, i + context)):
            m = '*' if a[j] != b[j] else ' '
            print(f"  {m}{j:7d}  {' '.join(a[j]):52s}   {' '.join(b[j])}")
        sys.exit(1)
print(f"identical over {n} instructions")
sys.exit(0)
