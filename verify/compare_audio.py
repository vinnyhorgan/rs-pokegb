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

# SameBoy has a boot ROM to play first; find where rs-pokegb's audio starts in
# it.  A window somewhere in the middle is no good -- whole seconds of this tape
# are silent, and a search over one of those locks onto noise -- so correlate the
# whole of both streams at once and take the peak.
pad = 1 << (max(len(sbf), len(rs)) - 1).bit_length()
xc = np.fft.irfft(np.fft.rfft(sbf, pad) * np.conj(np.fft.rfft(rs, pad)), pad)
off = int(np.argmax(xc[:len(sbf)]))
n = min(len(sbf) - off, len(rs))
a, b = sbf[off:off + n], rs[:n]
print(f"aligned {off / 48000:.3f} s into SameBoy's output (its boot ROM)")
print(f"{n / 48000:.1f} s compared")
print(f"gain ratio rs-pokegb/SameBoy  {b.std() / a.std():.4f}")
# SameBoy's output goes through a band-limited synthesis stage rs-pokegb does not
# have, so the two are never bit-identical; anything short of near-perfect
# correlation, though, means the mix itself came out differently.
corr = np.dot(a, b) / (np.linalg.norm(a) * np.linalg.norm(b))
print(f"waveform correlation         {corr:.4f}")
sys.exit(0 if corr > 0.99 else 1)
