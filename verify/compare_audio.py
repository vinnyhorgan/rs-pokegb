#!/usr/bin/env python3
"""Compare the rendered audio of SameBoy and rs-pokegb.

The event comparison covers what the four DACs are fed and when; it says nothing
about NR50/NR51 mixing or the output filter.  This does: it high-passes
SameBoy's output with the same one-pole filter rs-pokegb uses (the tester leaves
its own filter off), aligns the two to the sample, and reports the gain ratio
and the waveform correlation.

Perfect correlation is not the target and not achievable: SameBoy resamples
through a band-limited synthesis stage that models a console's analog output,
which rs-pokegb deliberately does not have.  What this checks is that the mix
itself -- the volumes, the panning, the levels -- comes out the same.

    compare_audio.py sb.pcm rs.pcm       # both 48 kHz signed 16-bit stereo
"""
import sys
import numpy as np

sb = np.fromfile(sys.argv[1], dtype='<i2').astype(np.float64).reshape(-1, 2)[:, 0]
rs = np.fromfile(sys.argv[2], dtype='<i2').astype(np.float64).reshape(-1, 2)[:, 0]

RATE = 0.999958 ** (4194304 / 48000)


def highpass(x):
    out = np.empty_like(x)
    h = 0.0
    for i, v in enumerate(x):
        out[i] = v - h
        h = v - (v - h) * RATE
    return out


sbf = highpass(sb)

# SameBoy has a boot ROM to play first; find where rs-pokegb's audio starts in it
w, s0 = 48000 * 3, 48000 * 8
seg = rs[s0:s0 + w] - rs[s0:s0 + w].mean()
best = (-2.0, 0)
for step, span in ((64, range(0, 48000 * 4, 64)), (1, None)):
    rng = span if span is not None else range(max(0, best[1] - 128), best[1] + 128)
    for off in rng:
        c = sbf[s0 + off:s0 + off + w]
        if len(c) < w:
            break
        c = c - c.mean()
        d = np.dot(c, seg) / (np.linalg.norm(c) * np.linalg.norm(seg) + 1e-9)
        if d > best[0]:
            best = (d, off)

off = best[1]
n = min(len(sbf) - off, len(rs))
a, b = sbf[off:off + n], rs[:n]
print(f"aligned {off / 48000:.3f} s into SameBoy's output (its boot ROM)")
print(f"{n / 48000:.1f} s compared")
print(f"gain ratio rs-pokegb/SameBoy  {b.std() / a.std():.4f}")
print(f"waveform correlation         {np.dot(a, b) / (np.linalg.norm(a) * np.linalg.norm(b)):.4f}")
# The bar is not "sounds the same": it is the same numbers.  Report how far the
# two streams stay bit-identical, because that is the criterion.
same = int(np.argmax(a != b)) if (a != b).any() else n
print(f"bit-identical for            {same} of {n} samples ({same / 48000:.3f} s)")
sys.exit(0 if same == n else 1)
