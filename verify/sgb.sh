#!/usr/bin/env bash
# Run Pokemon Blue through SameBoy and rs-pokegb as a Super Game Boy and diff
# the colours.
#
#   verify/sgb.sh <path to a patched SameBoy tree> [frames]
#   verify/sgb.sh --rs-only [frames]       reuse SameBoy's side, ~15 s
#
# This is the only tape here that can see a colour.  Every other tape reduces
# the panel to four shades, so a palette could be wrong in all of them and
# nothing would fail.  Four comparisons:
#
#   instruction lockstep   every instruction, as a hash per 65536 of them
#   machine state          the thirteen columns the other tapes use
#   SGB state              palettes, attribute map, transferred palettes,
#                          rendered shades and the packet receiver
#   colour frame           160x144 of RGB, the whole point
#
# Turning the SGB on changes what the CPU does: wOnSGB becomes 1 and the game
# takes its border and palette transfer path, so this is a different execution
# from the DMG tape, not the same one in colour.  That is why it is worth
# having -- it found the VRAM mode-3 lock, which Blue's DMG path never needs.
#
# Exits non-zero if anything differs.  Needs rom.gb in the repo root.
set -uo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
WORK=$HERE/work-sgb

RS_ONLY=0
if [ "${1:-}" = "--rs-only" ]; then RS_ONLY=1; shift; else
    SB=${1:?usage: verify/sgb.sh <sameboy tree> [frames]  |  verify/sgb.sh --rs-only [frames]}
    shift
fi
FRAMES=${1:-2170}

[ -f "$ROOT/rom.gb" ] || { echo "rom.gb not found in $ROOT" >&2; exit 1; }

FAIL=0
SUMMARY=$WORK/summary.txt
step() { "$@" 2>&1 | tee -a "$SUMMARY"; [ "${PIPESTATUS[0]}" -eq 0 ] || FAIL=1; }

"$HERE/build.sh" || exit 1
mkdir -p "$WORK/sb" "$WORK/rs"
ln -sf "$ROOT/rom.gb" "$WORK/sb/rom.gb"
ln -sf "$ROOT/rom.gb" "$WORK/rs/rom.gb"

if [ $RS_ONLY -eq 0 ]; then
    TESTER=$SB/build/bin/tester/sameboy_tester
    [ -x "$TESTER" ] || { echo "$TESTER not built" >&2; exit 1; }
    # --length is in seconds, with slack to reach the last frame asked for.
    SECONDS_ARG=$(( (FRAMES + 400) / 60 ))
    echo "== SameBoy as an SGB, $FRAMES frames"
    ( cd "$WORK/sb" && SB_HASH=1 SB_RENDER=1 SB_APURESET=1 SB_ZERO_RAM=1 \
        SB_HANDOFF="$WORK/sb/handoff.txt" SB_BLOCK="$WORK/sb/blocks.txt" \
        SB_SCRIPT2="$HERE/walk.txt" \
        "$TESTER" --sgb --length "$SECONDS_ARG" rom.gb > state.txt 2>/dev/null )
else
    [ -f "$WORK/sb/state.txt" ] || { echo "run verify/sgb.sh <sameboy tree> once first" >&2; exit 1; }
fi

: > "$SUMMARY"
echo "== rs-pokegb as an SGB, $FRAMES frames"
( cd "$WORK/rs" && PG_SGB=1 PG_HANDOFF="$WORK/sb/handoff.txt" \
    PG_BLOCK="$WORK/rs/blocks.txt" PG_SCRIPT="$HERE/walk.txt" PG_FRAMES="$FRAMES" \
    "$HERE/harness/target/release/harness" > state.txt 2>/dev/null )

echo
echo "== instruction lockstep"
step python3 "$HERE/compare_exec.py" "$WORK/sb/blocks.txt" "$WORK/rs/blocks.txt"
echo
echo "== machine state"
step python3 "$HERE/compare_state.py" "$WORK/sb/state.txt" "$WORK/rs/state.txt"
echo
echo "== the colours nothing else here can see"
step python3 "$HERE/compare_sgb.py" "$WORK/sb/state.txt" "$WORK/rs/state.txt"

# Deterministic, so the whole summary is checked in: this catches a comparison
# quietly covering less than it used to while still printing "identical".
#
# Unlike the other tapes this one does not pass yet: two frames of 2170 differ,
# and they are named in plan.md 8.5.  So the summary is pinned to what is
# currently true, and the two questions are kept apart -- "did anything change"
# and "is it finished".  A regression moves the summary; the open frames do not.
MATCHED=1
if [ "$FRAMES" -eq 2170 ]; then
    echo
    echo "== against verify/expected-sgb.txt"
    if diff -u "$HERE/expected-sgb.txt" "$SUMMARY"; then
        echo "summary matches"
    else
        echo "summary differs from verify/expected-sgb.txt (above)"
        MATCHED=0
        FAIL=1
    fi
fi

echo
if [ $FAIL -eq 0 ]; then
    echo "PASS"
elif [ $MATCHED -eq 1 ]; then
    echo "FAIL -- frames 271 and 1155, the two open items in plan.md 8.5."
    echo "        Nothing else moved: the summary still matches expected-sgb.txt."
else
    echo "FAIL -- and the summary moved.  Something regressed; diff above."
fi
exit $FAIL
