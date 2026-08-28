#!/usr/bin/env python3
"""Read a BizHawk .bk2 movie and emit the harness input-script format.

    bk2.py <movie.bk2> [-o out.txt] [--offset N] [--info]

The .bk2 "Input Log.txt" is one line per *hardware* frame from power-on
(the movie was recorded with EnableBIOS, so the boot ROM's frames are in
there too).  The harness script is sparse: "<frame> <keys>" only on the
frames where the held set changes, keys as a subset of DULRSTBA, "." for
none, plus "P" on a frame that pulls Power (a hard reset).  --offset shifts every frame number, which is how the boot-ROM frame
count is reconciled with whatever frame the consumer counts from.
"""
import sys, zipfile, argparse

# Column order inside the |....| of a GB Input Log, per its LogKey line.
COLS = "UDLRSTBA"           # Up Down Left Right Start Select B A   (col 8 = Power)
LOGKEY = "LogKey:#Up|Down|Left|Right|Start|Select|B|A|Power|"

def read(path):
    z = zipfile.ZipFile(path)
    hdr = dict(l.split(" ", 1) for l in z.read("Header.txt").decode().splitlines() if " " in l)
    log = z.read("Input Log.txt").decode().splitlines()
    if log[1] != LOGKEY:
        sys.exit("unexpected LogKey: %r" % log[1])
    frames = []
    for l in log[2:]:
        if not l.startswith("|"):
            continue
        b = l[1:-1]
        keys = "".join(COLS[i] for i in range(8) if b[i] != ".")
        # Column 8 is Power: a hard reset on that frame, not a held button.
        # It goes out as a "P" in the key set, which consumers that only look
        # for DULRSTBA ignore.  It is an edge, not a level -- the sparse format
        # emits it on the frame it happens and drops it on the next.
        if b[8] != ".":
            keys += "P"
        frames.append(keys)
    return hdr, frames

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("movie")
    ap.add_argument("-o", "--out")
    ap.add_argument("--offset", type=int, default=0)
    ap.add_argument("--info", action="store_true")
    a = ap.parse_args()
    hdr, frames = read(a.movie)
    if a.info:
        for k in ("Author", "GameName", "SHA1", "IsCGBMode", "GBC_Firmware_AGB",
                  "BoardName", "CycleCount", "Core", "emuVersion"):
            if k in hdr:
                print("%-18s %s" % (k, hdr[k]))
        print("%-18s %d" % ("frames", len(frames)))
        print("%-18s %d (%.1f%%)" % ("frames with input",
              sum(1 for f in frames if f), 100 * sum(1 for f in frames if f) / len(frames)))
        resets = [i for i, f in enumerate(frames) if "P" in f]
        print("%-18s %d %s" % ("resets", len(resets), resets if resets else ""))
        return
    out = open(a.out, "w") if a.out else sys.stdout
    prev = None
    for i, f in enumerate(frames):
        if f != prev:
            out.write("%d %s\n" % (i + a.offset, f or "."))
            prev = f
    if out is not sys.stdout:
        out.close()

main()
