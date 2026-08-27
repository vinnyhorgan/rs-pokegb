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
        return 0
    bad_total = 0
    for k in order:
        have = [v for v in common if k in a[v] and k in b[v]]
        if not have:
            continue
        bad = [v for v in have if a[v][k] != b[v][k]]
        bad_total += len(bad)
        print(f"   {k} {NAMES[k]:11s} {len(have) - len(bad):7d}/{len(have)} identical"
              + (f"   differs at {bad[:8]}" if bad else ""))
    return bad_total


af, ay = load(sb)
bf, by = load(rs)
bad = report(af, bf, FRAME_ORDER, "per frame, at 0x2024")
if ay or by:
    bad += report(ay, by, SAMPLE_ORDER, "periodic instruction samples")
sys.exit(1 if bad else 0)
