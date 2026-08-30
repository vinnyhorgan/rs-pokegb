#!/usr/bin/env bash
# Run Pokemon Blue through SameBoy and rs-pokegb side by side and diff them.
#
#   verify/run.sh <path to a patched SameBoy tree> [frames]
#
# Five comparisons, in order of how much they can see:
#
#   instruction lockstep   every instruction, as a hash per 65536 of them
#   machine state          once a frame at PC 0x2024, and every 5000 instructions
#   APU events             every DAC change and register write, on the APU tick
#   LCD transitions        every LCDC bit-7 change, on the APU tick
#   rendered audio         48 kHz PCM, correlated
#
# Exits non-zero if anything differs.  See verify/README.md; needs rom.gb
# (Pokemon Blue) in the repo root.
# Not `set -e`: every comparison runs and reports, and the script exits on the
# tally at the bottom rather than on the first difference.  The four emulator
# runs are a different matter -- there is nothing to compare if one of them died
# -- so each of those is checked by hand below.  Three of the five comparators
# used to pass on the truncated files a crash leaves behind.
set -uo pipefail

SB=${1:?usage: verify/run.sh <sameboy tree> [frames]}
FRAMES=${2:-9500}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
TESTER=$SB/build/bin/tester/sameboy_tester
WORK=$HERE/work

[ -f "$ROOT/rom.gb" ] || { echo "rom.gb not found in $ROOT" >&2; exit 1; }
[ -x "$TESTER" ] || { echo "$TESTER not built" >&2; exit 1; }

# The tester counts --length in seconds, and needs a little slack to reach the
# last frame the harness is asked for.
SECONDS_ARG=$(( (FRAMES + 400) / 60 ))
FAIL=0
SUMMARY=$WORK/summary.txt
step() { "$@" 2>&1 | tee -a "$SUMMARY"; [ "${PIPESTATUS[0]}" -eq 0 ] || FAIL=1; }

echo "== building the harness out of src/main.rs"
python3 "$HERE/mkharness.py" >/dev/null || exit 1
( cd "$HERE/harness" && cargo build --release >/dev/null 2>&1 ) || exit 1

mkdir -p "$WORK/sb" "$WORK/rs"
: > "$SUMMARY"
ln -sf "$ROOT/rom.gb" "$WORK/sb/rom.gb"
ln -sf "$ROOT/rom.gb" "$WORK/rs/rom.gb"

echo "== SameBoy, $FRAMES frames"
# SB_HANDOFF dumps the machine at $100, where the boot ROM hands over: rs-pokegb
# has no boot ROM, and hand-seeding four registers is not the same state.
( cd "$WORK/sb" && SB_HASH=1 SB_RENDER=1 SB_APURESET=1 SB_ZERO_RAM=1 \
    SB_HANDOFF="$WORK/sb/handoff.txt" SB_SAMPLE=5000 SB_BLOCK="$WORK/sb/blocks.txt" \
    SB_SCRIPT2="$HERE/walk.txt" SB_APU="$WORK/sb/apu.log" SB_LCD="$WORK/sb/lcd.log" \
    "$TESTER" --dmg --length "$SECONDS_ARG" rom.gb > state.txt 2>/dev/null ) \
    || { echo "sameboy_tester failed" >&2; exit 1; }

echo "== rs-pokegb, $FRAMES frames"
( cd "$WORK/rs" && PG_HANDOFF="$WORK/sb/handoff.txt" \
    PG_SAMPLE=5000 PG_BLOCK="$WORK/rs/blocks.txt" \
    PG_SCRIPT="$HERE/walk.txt" PG_FRAMES="$FRAMES" PG_APU="$WORK/rs/apu.log" \
    PG_LCD="$WORK/rs/lcd.log" PG_RGBA="$WORK/rs/rgba.txt" \
    "$HERE/harness/target/release/harness" > state.txt 2>/dev/null ) \
    || { echo "the harness failed" >&2; exit 1; }

echo
echo "== instruction lockstep"
step python3 "$HERE/compare_exec.py" "$WORK/sb/blocks.txt" "$WORK/rs/blocks.txt"
echo
echo "== machine state"
step python3 "$HERE/compare_state.py" "$WORK/sb/state.txt" "$WORK/rs/state.txt"
echo
echo "== cycle-stamped APU events"
step python3 "$HERE/compare_apu.py" "$WORK/sb/apu.log" "$WORK/rs/apu.log"
echo
echo "== the colour the shade hashes cannot see"
step cat "$WORK/rs/rgba.txt"
echo
echo "== the white flashes the frame hashes cannot see"
step python3 "$HERE/compare_lcd.py" "$WORK/sb/lcd.log" "$WORK/rs/lcd.log"

if python3 -c "import numpy" 2>/dev/null; then
    echo
    echo "== rendered audio (first 40 s)"
    ( cd "$WORK/sb" && SB_WAV="$WORK/sb/out.pcm" SB_APURESET=1 SB_ZERO_RAM=1 \
        SB_SCRIPT2="$HERE/walk.txt" "$TESTER" --dmg --length 40 rom.gb >/dev/null 2>&1 ) \
        || { echo "sameboy_tester failed rendering audio" >&2; exit 1; }
    ( cd "$WORK/rs" && PG_HANDOFF="$WORK/sb/handoff.txt" \
        PG_SCRIPT="$HERE/walk.txt" PG_FRAMES=2400 PG_WAV="$WORK/rs/out.pcm" \
        "$HERE/harness/target/release/harness" >/dev/null 2>&1 ) \
        || { echo "the harness failed rendering audio" >&2; exit 1; }
    step python3 "$HERE/compare_audio.py" "$WORK/sb/out.pcm" "$WORK/rs/out.pcm"
else
    echo
    echo "(numpy not installed: skipping the rendered-audio comparison)"
fi

# Every number above is deterministic, so the whole summary is checked in.  A
# comparison that quietly stops covering something still prints "identical";
# this catches the count going down.
if [ "$FRAMES" -eq 9500 ]; then
    echo
    echo "== against verify/expected.txt"
    if diff -u "$HERE/expected.txt" "$SUMMARY"; then
        echo "summary matches"
    else
        echo "summary differs from verify/expected.txt (above)"
        FAIL=1
    fi
fi

echo
if [ $FAIL -eq 0 ]; then echo "PASS"; else echo "FAIL"; fi
exit $FAIL
