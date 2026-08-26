#!/usr/bin/env bash
# Run Pokemon Blue through SameBoy and rs-pokegb side by side and diff them.
#
#   verify/run.sh <path to a patched SameBoy tree> [frames]
#
# See verify/README.md for what the two comparisons mean and how to patch
# SameBoy.  Needs rom.gb (Pokemon Blue) in the repo root.
set -euo pipefail

SB=${1:?usage: verify/run.sh <sameboy tree> [frames]}
FRAMES=${2:-8000}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
TESTER=$SB/build/bin/tester/sameboy_tester
WORK=$HERE/work

[ -f "$ROOT/rom.gb" ] || { echo "rom.gb not found in $ROOT" >&2; exit 1; }
[ -x "$TESTER" ] || { echo "$TESTER not built" >&2; exit 1; }

# The tester counts --length in seconds, and needs a little slack to reach the
# last frame the harness is asked for.
SECONDS_ARG=$(( (FRAMES + 400) / 60 ))

echo "== building the harness out of src/main.rs"
python3 "$HERE/mkharness.py" >/dev/null
( cd "$HERE/harness" && cargo build --release >/dev/null 2>&1 )

mkdir -p "$WORK/sb" "$WORK/rs"
ln -sf "$ROOT/rom.gb" "$WORK/sb/rom.gb"
ln -sf "$ROOT/rom.gb" "$WORK/rs/rom.gb"

echo "== SameBoy, $FRAMES frames"
( cd "$WORK/sb" && SB_HASH=1 SB_RENDER=1 SB_APURESET=1 SB_ZERO_RAM=1 \
    SB_SCRIPT2="$HERE/input.txt" SB_APU="$WORK/sb/apu.log" SB_LCD="$WORK/sb/lcd.log" \
    "$TESTER" --dmg --length "$SECONDS_ARG" rom.gb > state.txt 2>/dev/null )

echo "== rs-pokegb, $FRAMES frames"
# the state SameBoy's boot ROM leaves behind, which rs-pokegb never runs
( cd "$WORK/rs" && PG_DIV=0xBC9C PG_LCDC=0x91 PG_LY=144 PG_DOT=0 \
    PG_SCRIPT="$HERE/input.txt" PG_FRAMES="$FRAMES" PG_APU="$WORK/rs/apu.log" \
    PG_LCD="$WORK/rs/lcd.log" \
    "$HERE/harness/target/release/harness" > state.txt 2>/dev/null )

echo
echo "== per-frame machine state"
python3 "$HERE/compare_state.py" "$WORK/sb/state.txt" "$WORK/rs/state.txt"
echo
echo "== cycle-stamped APU events"
python3 "$HERE/compare_apu.py" "$WORK/sb/apu.log" "$WORK/rs/apu.log"
echo
echo "== the white flashes the frame hashes cannot see"
python3 "$HERE/compare_lcd.py" "$WORK/sb/lcd.log" "$WORK/rs/lcd.log"

if python3 -c "import numpy" 2>/dev/null; then
    echo
    echo "== rendered audio (first 40 s)"
    ( cd "$WORK/sb" && SB_WAV="$WORK/sb/out.pcm" SB_APURESET=1 SB_ZERO_RAM=1 \
        SB_SCRIPT2="$HERE/input.txt" "$TESTER" --dmg --length 40 rom.gb >/dev/null 2>&1 )
    ( cd "$WORK/rs" && PG_DIV=0xBC9C PG_LCDC=0x91 PG_LY=144 PG_DOT=0 \
        PG_SCRIPT="$HERE/input.txt" PG_FRAMES=2200 PG_WAV="$WORK/rs/out.pcm" \
        "$HERE/harness/target/release/harness" >/dev/null 2>&1 )
    python3 "$HERE/compare_audio.py" "$WORK/sb/out.pcm" "$WORK/rs/out.pcm"
else
    echo
    echo "(numpy not installed: skipping the rendered-audio comparison)"
fi
