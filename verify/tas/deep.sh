#!/usr/bin/env bash
# The deep comparison: run the whole movie through SameBoy and rs-pokegb and
# diff both the full thirteen-column frame hash of verify/compare_state.py and
# the per-instruction block hash of verify/compare_exec.py.
#
# The frame hash is one sample per frame -- 317695 of them across about 1.4
# billion instructions.  A register that is wrong only between two samples is
# invisible to it, and LY and the STAT mode are wrong between samples for a
# living.  The block hash covers every instruction the movie executes.
#
#   verify/tas/deep.sh <rom.gb> <cgb_agb_boot.bin> [frames]
#   verify/tas/deep.sh --rs-only [frames]      reuse SameBoy's side
#
# replay.sh answers "does the movie play"; this answers "did the machine look
# the same while it played".  Both emulators run in parallel: about 16 minutes
# for the whole 317695 frames.
#
# --rs-only re-runs only rs-pokegb against the hash SameBoy already produced,
# which is the loop to iterate in -- SameBoy's side does not change unless the
# patch or the movie does.  About 9 minutes for the whole movie, and a lot less
# with a frame count: `--rs-only 42000` is 70 seconds and covers the first of
# every class of screen fault found so far.  It needs a full run first.
#
# MOVIE names a script in this directory (default "wr") and picks its own run/
# directory, so two movies do not overwrite each other's hashes or handoff:
#
#   MOVIE=geg verify/tas/deep.sh --rs-only
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
MOVIE=${MOVIE:-wr}
TAS=$HERE/$MOVIE.txt
[ -f "$TAS" ] || { echo "no such movie script: $TAS" >&2; exit 1; }
W=$HERE/run
[ "$MOVIE" = wr ] || W=$HERE/run-$MOVIE
case "$MOVIE" in wr) FULL=317695 ;; geg) FULL=36057 ;; *) FULL= ;; esac
SB=${SAMEBOY:-$HERE/../../../SameBoy/build/bin/tester/sameboy_tester}
HARNESS=${HARNESS:-$HERE/../harness/target/release/harness}

if [ "${1:-}" = "--rs-only" ]; then
    N=${2:-${FULL:?give a frame count for $MOVIE}}
    [ -s "$W/deep/sb/hash.txt" ] || { echo "no SameBoy hash yet: run deep.sh in full once" >&2; exit 1; }
    ROM=$(readlink -f "$W/deep/sb/rom.gb")
else
    ROM=${1:?usage: deep.sh <rom.gb> <boot.bin> [frames]  |  deep.sh --rs-only [frames]}
    BOOT=${2:?usage: deep.sh <rom.gb> <boot.bin> [frames]  |  deep.sh --rs-only [frames]}
    N=${3:-${FULL:?give a frame count for $MOVIE}}
fi
[ -s "$W/handoff.txt" ] || { echo "no handoff.txt: run replay.sh once" >&2; exit 1; }
mkdir -p "$W/deep/sb" "$W/deep/pg"
ln -sf "$ROM" "$W/deep/sb/rom.gb"; ln -sf "$ROM" "$W/deep/pg/rom.gb"

# The tester counts --length in seconds, and needs slack to reach the last frame.
if [ "${1:-}" != "--rs-only" ]; then
    ( cd "$W/deep/sb" && SB_TAS="$TAS" SB_HASH=1 SB_RENDER=1 \
        SB_BLOCK="$W/deep/sb/blocks.txt" \
        "$SB" --agb --boot "$BOOT" --length $((N / 60 + 5)) rom.gb > hash.txt 2>/dev/null ) &
    sb=$!
fi
( cd "$W/deep/pg" && PG_AGB=1 PG_HANDOFF="$W/handoff.txt" PG_TAS="$TAS" \
    PG_HWFRAMES="$N" PG_BLOCK="$W/deep/pg/blocks.txt" "$HARNESS" > hash.txt 2>/dev/null ) &
pg=$!
[ "${1:-}" = "--rs-only" ] || wait "$sb" || { echo "SameBoy failed" >&2; exit 1; }
wait "$pg" || { echo "rs-pokegb failed" >&2; exit 1; }
FAIL=0
SUMMARY=$W/deep/summary.txt
: > "$SUMMARY"
step() { "$@" 2>&1 | tee -a "$SUMMARY"; [ "${PIPESTATUS[0]}" -eq 0 ] || FAIL=1; }

step python3 "$HERE/../compare_state.py" "$W/deep/sb/hash.txt" "$W/deep/pg/hash.txt"
if [ -s "$W/deep/sb/blocks.txt" ]; then
    echo | tee -a "$SUMMARY"
    echo "-- instruction lockstep" | tee -a "$SUMMARY"
    # A run shorter than the whole movie is short on purpose, and the
    # comparator has to be told so -- otherwise rs-pokegb's 1990 blocks against
    # SameBoy's 16026 read as an emulator that stopped.
    SHORT=
    [ "$N" = "${FULL:-}" ] || SHORT=--short-ok
    step python3 "$HERE/../compare_exec.py" "$W/deep/sb/blocks.txt" "$W/deep/pg/blocks.txt" $SHORT
else
    # Loudly, and into the summary.  This used to be one quiet line on stdout,
    # so a --rs-only run with no SameBoy blocks to hand dropped the entire
    # instruction lockstep and still printed a bare PASS -- and --rs-only is
    # the mode the contract recommends iterating in.
    echo | tee -a "$SUMMARY"
    echo "-- instruction lockstep NOT RUN: no SameBoy block hash" | tee -a "$SUMMARY"
    echo "   run deep.sh in full once; this compared frame samples only" | tee -a "$SUMMARY"
    SKIPPED=1
fi

# Every number above is deterministic, so the whole summary is checked in.  A
# comparison that quietly stops covering something still prints "identical";
# this catches the count going down.
EXPECTED=$HERE/expected-$MOVIE.txt
if [ -n "${FULL:-}" ] && [ "$N" -eq "$FULL" ] && [ -f "$EXPECTED" ]; then
    echo
    echo "== against $(basename "$EXPECTED")"
    if diff -u "$EXPECTED" "$SUMMARY"; then
        echo "summary matches"
    else
        echo "summary differs from $EXPECTED (above)"
        FAIL=1
    fi
fi

echo
if [ $FAIL -ne 0 ]; then
    echo "FAIL"
elif [ -n "${SKIPPED:-}" ]; then
    echo "PASS (frame samples only -- no instruction lockstep)"
else
    echo "PASS"
fi
exit $FAIL
