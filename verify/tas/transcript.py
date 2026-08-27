#!/usr/bin/env python3
"""SB_TEXT log -> readable transcript.  Gen 1 prints one character per frame,
so a line is emitted once, at its final length."""
import sys, re
lo = int(sys.argv[2]) if len(sys.argv) > 2 else 0
hi = int(sys.argv[3]) if len(sys.argv) > 3 else 1 << 30
out = []
for b in open(sys.argv[1]).read().split("=== ")[1:]:
    hdr, *rows = b.rstrip().split("\n")
    f = int(hdr.split()[0]); m = hdr.split("map=")[-1]
    if f < lo or f > hi: continue
    for r in rows:
        t = r.strip("|").strip("# ").rstrip()
        if len(re.findall(r"[A-Za-z]{2}", t)) < 1: continue
        if out and out[-1][2] == m and out[-1][1].startswith(t):
            continue
        if out and out[-1][2] == m and t.startswith(out[-1][1]):
            out[-1] = (f, t, m); continue
        out.append((f, t, m))
seen = set(); res = []
for f, t, m in out:
    if (t, m) in seen: continue
    seen.add((t, m)); res.append((f, t, m))
for f, t, m in res:
    sys.stdout.write("%7d %-4s %s\n" % (f, m, t))
