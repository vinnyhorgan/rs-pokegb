#!/usr/bin/env python3
"""Diff the SGB colour streams of SameBoy and rs-pokegb, frame by frame.

    verify/compare_sgb.py <sameboy state.txt> <rs-pokegb state.txt>

Both sides emit one `G` record per frame, written by Tester/main.c's
sb_sgb_state and verify/harness_tail.rs's harness_sgb.  The columns:

    pal   the four palettes in play, as PAL_SET left them
    attr  one palette index per 8x8 cell, as ATTR_BLK left them
    ram   all 512 palettes PAL_TRN transferred through the screen
    eff   the shades actually rendered -- what MASK_FREEZE holds up
    recv  the packet receiver: its three ready flags, the bit index, the
          partial command, the mask mode, the transfer countdown and
          destination, and the player count MLT_REQ set
    rgb   the finished colour frame, 160x144 of RGBA

`rgb` is the only column in this repository that can see a colour at all.  Every
other column here and in every other tape reduces the panel to four shades, so
a palette could be wrong in all of them and nothing would fail.

The `rgb` column is compared only from the frame SameBoy stops drawing its own
SGB intro.  That animation is the SNES boot program's output, not the game's:
SameBoy holds the CPU halted for its first 106 frames and then paints over the
game until intro_animation reaches 200.  rs-pokegb has no boot ROM -- which is
the premise of the $100 handoff every tape here uses -- so it has nothing to
draw there.  The frames are counted and named rather than quietly skipped.
"""
import sys

INTRO_LENGTH = 200
COLUMNS = ["pal", "attr", "ram", "eff", "recv", "rgb"]
LABEL = {
    "pal":  "palettes in play",
    "attr": "attribute map",
    "ram":  "transferred palettes",
    "eff":  "rendered shades",
    "recv": "packet receiver",
    "rgb":  "colour frame",
}


def load(path):
    out = {}
    for line in open(path):
        if not line.startswith("G "):
            continue
        f = line.split()
        out[int(f[1])] = dict(zip(f[2::2], f[3::2]))
    return out


def main():
    sb, rs = load(sys.argv[1]), load(sys.argv[2])
    frames = sorted(set(sb) & set(rs))
    if not frames:
        print("no SGB frames in common -- was --sgb / PG_SGB set on both sides?")
        return 1

    # SameBoy stamps every record with its intro counter; the first frame it
    # reaches full length is the first frame it draws the game rather than the
    # animation.  Derive the gate from the data instead of hard-coding it.
    intro = [f for f in frames if int(sb[f].get("intro", INTRO_LENGTH)) < INTRO_LENGTH]
    first_rgb = max(intro) + 1 if intro else frames[0]

    print("-- per frame, at 0x2024: %d samples in common" % len(frames))
    fail = 0
    for col in COLUMNS:
        window = [f for f in frames if f >= first_rgb] if col == "rgb" else frames
        same = sum(1 for f in window if sb[f][col] == rs[f][col])
        note = ""
        if col == "rgb" and intro:
            note = "   (from %d; %d earlier frames are SameBoy's SGB intro)" % (
                first_rgb, len(intro))
        print("   %-5s %-22s %d/%d identical%s" % (col, LABEL[col], same, len(window), note))
        if same != len(window):
            fail = 1
            bad = [f for f in window if sb[f][col] != rs[f][col]]
            print("         first differing frames: %s" % (
                " ".join(str(f) for f in bad[:10]) + (" ..." if len(bad) > 10 else "")))

    # A column that never changes over a whole tape is a column the tape does
    # not exercise, and it would read "identical" forever.  Say how much of the
    # colour path this run actually moved.
    print("-- what the tape exercised")
    for col in COLUMNS:
        n = len({sb[f][col] for f in frames})
        print("   %-5s %d distinct value%s" % (col, n, "" if n == 1 else "s"))
    return fail


if __name__ == "__main__":
    sys.exit(main())
