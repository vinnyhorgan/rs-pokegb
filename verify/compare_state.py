#!/usr/bin/env python3
"""Diff the per-frame state hashes of SameBoy and rs-pokegb.

Both emulators hash at PC 0x2024, the top of Pokemon's v-blank handler:
  F  the 160x144 screen, as four shades
  T  video RAM          O  OAM plus SCY/SCX
  R  LCDC SCY SCX BGP OBP0 OBP1 WY WX
  W  work RAM C000-DFFF  P  the APU register file FF10-FF3F
"""
import sys
sb, rs = sys.argv[1], sys.argv[2]


def load(fn):
    d = {k: {} for k in 'FTORWP'}
    for l in open(fn):
        p = l.split()
        if not p:
            continue
        if p[0] == 'F':
            d['F'][int(p[1])] = p[2]
        elif p[0] == 'P':
            d['P'][int(p[1])] = p[2]
        elif p[0] == 'T':
            v = int(p[1])
            d['T'][v], d['O'][v], d['R'][v], d['W'][v] = p[2], p[4], p[6], p[8]
    return d


a, b = load(sb), load(rs)
for k, what in zip('FTORWP', ['screen', 'vram', 'oam', 'video regs', 'wram', 'apu regs']):
    frames = [v for v in a[k] if v in b[k]]
    bad = [v for v in frames if a[k][v] != b[k][v]]
    print(f"{k} {what:11s} {len(frames) - len(bad):5d}/{len(frames)} frames identical"
          + (f"   differs at {bad[:8]}" if bad else ""))
