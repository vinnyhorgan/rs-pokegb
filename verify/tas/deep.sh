#!/usr/bin/env bash
# The deep comparison: run the whole movie through SameBoy and rs-pokegb and
# diff the full thirteen-column frame hash of verify/compare_state.py.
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
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
W=$HERE/run
SB=${SAMEBOY:-$HERE/../../../SameBoy/build/bin/tester/sameboy_tester}
HARNESS=${HARNESS:-$HERE/../harness/target/release/harness}

if [ "${1:-}" = "--rs-only" ]; then
    N=${2:-317695}
    [ -s "$W/deep/sb/hash.txt" ] || { echo "no SameBoy hash yet: run deep.sh in full once" >&2; exit 1; }
    ROM=$(readlink -f "$W/deep/sb/rom.gb")
else
    ROM=${1:?usage: deep.sh <rom.gb> <boot.bin> [frames]  |  deep.sh --rs-only [frames]}
    BOOT=${2:?usage: deep.sh <rom.gb> <boot.bin> [frames]  |  deep.sh --rs-only [frames]}
    N=${3:-317695}
fi
[ -s "$W/handoff.txt" ] || { echo "no handoff.txt: run replay.sh once" >&2; exit 1; }
mkdir -p "$W/deep/sb" "$W/deep/pg"
ln -sf "$ROM" "$W/deep/sb/rom.gb"; ln -sf "$ROM" "$W/deep/pg/rom.gb"

# The tester counts --length in seconds, and needs slack to reach the last frame.
if [ "${1:-}" != "--rs-only" ]; then
    ( cd "$W/deep/sb" && SB_TAS="$HERE/wr.txt" SB_HASH=1 SB_RENDER=1 \
        "$SB" --agb --boot "$BOOT" --length $((N / 60 + 5)) rom.gb > hash.txt 2>/dev/null ) &
    sb=$!
fi
( cd "$W/deep/pg" && PG_AGB=1 PG_HANDOFF="$W/handoff.txt" PG_TAS="$HERE/wr.txt" \
    PG_HWFRAMES="$N" "$HARNESS" > hash.txt 2>/dev/null ) &
pg=$!
[ "${1:-}" = "--rs-only" ] || wait "$sb" || { echo "SameBoy failed" >&2; exit 1; }
wait "$pg" || { echo "rs-pokegb failed" >&2; exit 1; }
python3 "$HERE/../compare_state.py" "$W/deep/sb/hash.txt" "$W/deep/pg/hash.txt"
