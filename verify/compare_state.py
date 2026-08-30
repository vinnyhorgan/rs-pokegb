#!/usr/bin/env python3
"""Diff the per-sample machine-state hashes of SameBoy and rs-pokegb.

Two streams, both emitted by both emulators:

  X  once per game frame, at PC 0x2024 -- the top of Pokemon's v-blank handler,
     which is a point they reach on the same instruction
  Y  every PG_SAMPLE/SB_SAMPLE instructions from the first 0x2024, so the phase
     inside the frame walks and a divergence that heals before the next v-blank
     still gets caught

Columns, each hashed separately so a failure names the region:

  F  the 160x144 screen, as four shades   T  video RAM
  O  OAM plus SCY/SCX                     R  LCDC SCY SCX BGP OBP0 OBP1 WY WX
  W  work RAM C000-DFFF                   P  the APU register file FF10-FF3F
  H  HRAM FF80-FFFE                       I  the IO registers rs-pokegb models
  L  LY and the STAT mode bits            E  IE
  C  AF BC DE HL SP IME and the 16-bit DIV counter
  S  cartridge SRAM                       M  the MBC bank registers
"""
import sys
sb, rs = sys.argv[1], sys.argv[2]

NAMES = {
    'F': 'screen', 'T': 'vram', 'O': 'oam', 'R': 'video regs', 'W': 'wram',
    'P': 'apu regs', 'H': 'hram', 'I': 'io regs', 'L': 'ly/stat', 'E': 'ie',
    'C': 'cpu', 'S': 'sram', 'M': 'mbc',
}
# the order they are reported in
FRAME_ORDER = 'FTORWPHILECSM'
SAMPLE_ORDER = 'HILECMWTO'


def load(fn):
    frame = {}
    sample = {}
    for l in open(fn):
        p = l.split()
        if not p:
            continue
        if p[0] == 'F':
            frame.setdefault(int(p[1]), {})['F'] = p[2]
        elif p[0] == 'P':
            frame.setdefault(int(p[1]), {})['P'] = p[2]
        elif p[0] == 'T':
            d = frame.setdefault(int(p[1]), {})
            d['T'], d['O'], d['R'], d['W'] = p[2], p[4], p[6], p[8]
        elif p[0] in 'XY':
            d = (frame if p[0] == 'X' else sample).setdefault(int(p[1]), {})
            for i in range(2, len(p) - 1, 2):
                d[p[i]] = p[i + 1]
    return frame, sample


def report(a, b, order, what):
    common = sorted(set(a) & set(b))
    print(f"-- {what}: {len(common)} samples in common")
    if not common:
        # Two empty files have nothing that differs, which used to be reported
        # as agreement and exit 0.  A run that produced no samples at all is a
        # harness that died, and the whole point of this script is to notice.
        print("   NOTHING TO COMPARE -- one of the two runs produced no samples")
        return 1
    bad_total = 0
    for k in order:
        have = [v for v in common if k in a[v] and k in b[v]]
        if not have:
            # A column one side stopped emitting was skipped in silence, so a
            # stream that lost a whole region still reported every remaining
            # region as identical.
            if any(k in a[v] for v in common) or any(k in b[v] for v in common):
                print(f"   {k} {NAMES[k]:11s} MISSING from one of the two runs")
                bad_total += 1
            continue
        bad = [v for v in have if a[v][k] != b[v][k]]
        note = ''
        if k == 'L':
            # SameBoy renders a line with objects or a window in one go and
            # leaves STAT reading mode 3 for a flat 300 dots afterwards.  Nothing
            # in the game can see that -- it only does it when the h-blank STAT
            # interrupt is off -- but a sample taken straight out of the register
            # can, and there is no dot for rs-pokegb to agree on.
            batched = [v for v in bad if a[v].get('b') == '1']
            bad = [v for v in bad if a[v].get('b') != '1']
            if batched:
                note = f"   ({len(batched)} more inside SameBoy's batched mode 3)"
        bad_total += len(bad)
        print(f"   {k} {NAMES[k]:11s} {len(have) - len(bad):7d}/{len(have)} identical"
              + (f"   differs at {bad[:8]}" if bad else "") + note)
    return bad_total


af, ay = load(sb)
bf, by = load(rs)
bad = report(af, bf, FRAME_ORDER, "per frame, at 0x2024")
if ay or by:
    bad += report(ay, by, SAMPLE_ORDER, "periodic instruction samples")
sys.exit(1 if bad else 0)
