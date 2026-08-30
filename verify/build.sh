#!/usr/bin/env bash
# Regenerate the instrumented harness from src/main.rs and build it.
#
#   verify/build.sh
#
# Every inner loop in verify/ starts here.  It exists because the obvious
# one-liner is a trap: `cargo build | grep error || true` returns grep's exit
# status, so a build that failed reuses the previous binary and every
# measurement after it silently describes the old code.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
python3 "$HERE/mkharness.py" >/dev/null || { echo "mkharness.py failed" >&2; exit 1; }
( cd "$HERE/harness" && cargo build --release >/tmp/rs-pokegb-build.log 2>&1 ) || {
    echo "harness build failed:" >&2; tail -20 /tmp/rs-pokegb-build.log >&2; exit 1; }

# The harness is a slice of src/main.rs: mkharness.py keeps the emulator and
# drops the window, the input handling and the frame loop that drive it.  Those
# lines are not measured by anything here and cannot be -- but if they are never
# compiled either, a rename in the emulator can break the actual program while
# every tape still passes.  Build it too.
( cd "$HERE/.." && cargo build --release >/tmp/rs-pokegb-bin.log 2>&1 ) || {
    echo "rs-pokegb build failed:" >&2; tail -20 /tmp/rs-pokegb-bin.log >&2; exit 1; }

# The save-state and rewind check.  `PG_STATETEST` is the only thing in this
# repository that measures either -- the window layer they belong to is cut out
# of the harness, so no tape can reach them -- and it was documented in three
# places as exactly that while being run by no script at all.  Four seconds on
# every build is the right price for it.
#
# Twice over, because with the SGB off every field of `Sgb` keeps its default
# for the whole test: a field dropped from its pack list would round-trip
# perfectly and prove nothing.
ROOT=$(cd "$HERE/.." && pwd)
LOG=/tmp/rs-pokegb-statetest.log
if [ -f "$ROOT/rom.gb" ]; then
    for mode in dmg sgb; do
        if [ "$mode" = sgb ]; then export PG_SGB=1; else unset PG_SGB; fi
        ( cd "$ROOT" && PG_STATETEST=1 "$HERE/harness/target/release/harness" \
            >/dev/null 2>"$LOG" ) || {
                echo "state test ($mode) failed:" >&2
                grep 'state test' "$LOG" >&2
                exit 1; }
        grep 'state test' "$LOG" | sed "s/^state test: /  $mode: /"
    done
    unset PG_SGB
else
    echo "  (no rom.gb: skipping the save-state and rewind check)"
fi
