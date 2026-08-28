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
