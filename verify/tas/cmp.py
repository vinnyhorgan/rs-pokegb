#!/usr/bin/env python3
"""Align a SameBoy movie trace against the Gambatte one and report every
disagreement.

SameBoy tags a sample with the frame it is *in*; Gambatte with the frame it just
*finished*.  Same instant, different label -- hence the offset search.
"""
import sys


def load_gb(p):
    return {int(f[0]): tuple(f[3:]) for f in (l.split() for l in open(p))}


def load_sb(p):
    return {int(f[1].split('=')[1]): tuple(f[2:]) for f in (l.split() for l in open(p))}


g, s = load_gb(sys.argv[1]), load_sb(sys.argv[2])
off = max(range(-4, 5),
          key=lambda o: sum(1 for hw in s if hw + o in g and g[hw + o] == s[hw]))
common = [hw for hw in sorted(s) if hw + off in g]
bad = [hw for hw in common if g[hw + off] != s[hw]]
print("offset %d | %d frames compared | %d mismatches" % (off, len(common), len(bad)))
for hw in bad[:5]:
    print("  sameboy frame %d\n    gambatte %s\n    sameboy  %s" % (hw, g[hw + off], s[hw]))
sys.exit(1 if bad else 0)
