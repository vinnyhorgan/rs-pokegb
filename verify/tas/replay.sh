#!/bin/sh
# Replay a movie under all three emulators and diff them.
#
#   replay.sh <rom.gb> <cgb_agb_boot.bin> [frames]
#   MOVIE=geg replay.sh <rom.gb> <cgb_agb_boot.bin>
#
# MOVIE names a script in this directory (default "wr", the MrWint run) and
# picks its own run/ directory, so two movies do not overwrite each other's
# handoff or traces.  Both must be AGB movies recorded against the same boot
# ROM: check the header's GBC_Firmware_AGB hash before adding one.
#
# Gambatte is the reference: it is the core the movie was recorded on, and the
# whole run reproduces cycle-exactly against the header's CycleCount.
set -u
fail=0
here=$(cd "$(dirname "$0")" && pwd)
ROM=${1:?usage: replay.sh <rom.gb> <boot.bin> [frames]}
BOOT=${2:?usage: replay.sh <rom.gb> <boot.bin> [frames]}
MOVIE=${MOVIE:-wr}
TAS=$here/$MOVIE.txt
[ -f "$TAS" ] || { echo "no such movie script: $TAS" >&2; exit 1; }
N=${3:-}
if [ -z "$N" ]; then
    case "$MOVIE" in
        wr)  N=317695 ;;
        geg) N=36057 ;;
        *)   echo "give a frame count for $MOVIE" >&2; exit 1 ;;
    esac
fi
SB=${SAMEBOY:-$here/../../../SameBoy/build/bin/tester/sameboy_tester}
HARNESS=${HARNESS:-$here/../harness/target/release/harness}
W=$here/run
[ "$MOVIE" = wr ] || W=$here/run-$MOVIE
rm -rf "$W/sav"
mkdir -p "$W/sav" "$W/pg"

echo "== gambatte (reference)"
"$here/gbdrv" --rom "$ROM" --bios "$BOOT" --savedir "$W/sav" \
              --tas "$TAS" --length "$N" --trace "$W/gb.txt" || exit 1

echo "== sameboy"
( cd "$here" && SB_TAS="$TAS" SB_TRACE="$W/sb.txt" SB_TRACE_EVERY=1 \
    "$SB" --agb --boot "$BOOT" --length $((N / 60 + 5)) "$ROM" >/dev/null 2>&1 ) || exit 1
python3 "$here/cmp.py" "$W/gb.txt" "$W/sb.txt" || fail=1

echo "== rs-pokegb"
# It has no boot ROM and cannot run the AGB firmware, so it starts from the
# machine SameBoy hands it at the game's first v-blank.
( cd "$here" && SB_TAS="$TAS" SB_HANDOFF="$W/handoff.txt" SB_HANDOFF_AT=0x100 \
    "$SB" --agb --boot "$BOOT" --length 12 "$ROM" >/dev/null 2>&1 ) || exit 1
ln -sf "$ROM" "$W/pg/rom.gb"
( cd "$W/pg" && PG_AGB=1 PG_HANDOFF=../handoff.txt PG_TAS="$TAS" \
    PG_TRACE=pg.txt PG_HWFRAMES="$N" "$HARNESS" >/dev/null 2>&1 ) || exit 1
python3 - "$W/gb.txt" "$W/pg/pg.txt" <<'PY'
import sys
# rs-pokegb starts from a handoff and gambatte does not, so the frames before
# the two first agree are not comparable and are dropped.  The floor is the
# point of this constant: with no bound on how late that first agreement may
# come, a run that disagreed for three hundred thousand frames and then matched
# on the last one had nothing left to compare and printed a pass.
START = 198
def load(p): return {int(l.split()[0]): tuple(l.split()[3:]) for l in open(p)}
g, p = load(sys.argv[1]), load(sys.argv[2])
c = sorted(set(g) & set(p))
ok = [i for i in c if g[i] == p[i]]
if not ok or ok[0] > START:
    print("rs-pokegb: does not agree with gambatte until frame %s, and should by %d"
          % (ok[0] if ok else "ever", START))
    sys.exit(1)
bad = [i for i in c if i >= ok[0] and g[i] != p[i]]
print("rs-pokegb: follows gambatte from frame %d to %s" %
      (ok[0], bad[0] - 1 if bad else c[-1]))
sys.exit(1 if bad else 0)
PY
[ $? -eq 0 ] || fail=1

if [ "$fail" -eq 0 ]; then echo "PASS"; else echo "FAIL"; fi
exit "$fail"
