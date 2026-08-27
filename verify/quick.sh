#!/usr/bin/env bash
# Re-run only the rs-pokegb half of the DMG tape and diff it against the
# SameBoy outputs already sitting in verify/work/sb.
#
#   verify/quick.sh
#
# About 25 seconds, against about seven minutes for the full verify/run.sh.
# This is the loop to iterate in: run.sh once to lay down SameBoy's side, then
# quick.sh after every edit.  SameBoy's outputs do not change unless the patch
# or the tape does, so reusing them costs nothing and saves the other six
# minutes.  Run the full run.sh again before believing any final number -- it
# also checks the APU, the LCD flashes, the rendered audio and expected.txt.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
W=$HERE/work
[ -f "$W/sb/state.txt" ] || { echo "run verify/run.sh <sameboy tree> once first" >&2; exit 1; }
"$HERE/build.sh" || exit 1
( cd "$W/rs" && PG_HANDOFF="$W/sb/handoff.txt" PG_SAMPLE=5000 PG_BLOCK="$W/rs/blocks.txt" \
    PG_SCRIPT="$HERE/walk.txt" PG_FRAMES=9500 PG_APU="$W/rs/apu.log" PG_LCD="$W/rs/lcd.log" \
    "$HERE/harness/target/release/harness" > "$W/rs/state.txt" 2>/dev/null )
python3 "$HERE/compare_exec.py" "$W/sb/blocks.txt" "$W/rs/blocks.txt" | tail -2
python3 "$HERE/compare_state.py" "$W/sb/state.txt" "$W/rs/state.txt"
