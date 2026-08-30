#!/usr/bin/env bash
# Rebuild the whole ~/blue workspace on a fresh machine.
#
#   git clone https://github.com/vinnyhorgan/rs-pokegb ~/blue/rs-pokegb
#   ~/blue/rs-pokegb/tools/bootstrap.sh
#
# Everything here is reconstructable from git plus the two patches in this repo.
# What is NOT, and has to be copied across by hand, is listed at the end: the
# ROM, the boot ROMs and the movie files are copyrighted and are in no repo.
#
# Safe to re-run: every step skips work already done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
BLUE=$(cd "$HERE/.." && pwd)
J=$(nproc 2>/dev/null || echo 4)

say() { printf '\n== %s\n' "$*"; }

need() {
    command -v "$1" >/dev/null || {
        echo "missing: $1 -- $2" >&2
        exit 1
    }
}

say "checking tools"
need git    "pacman -S git"
need cargo  "pacman -S rustup && rustup default stable"
need make   "pacman -S base-devel"
need scons  "pacman -S scons"
need python3 "pacman -S python"
need rgbasm "pacman -S rgbds        # SameBoy builds its own boot ROMs with it"
echo "ok"

# A tree that is upstream plus a patch: clone it, park it on the base commit the
# patch was cut against, and apply.  The local commits that were made here do not
# survive, but the *tree* is identical -- and both patches are always regenerated
# with `git diff <base>`, so nothing downstream can tell the difference.
tree() {
    local dir=$1 url=$2 base=$3 patch=${4:-}
    if [ -d "$BLUE/$dir/.git" ]; then
        echo "$dir already present, leaving it alone"
        return
    fi
    say "$dir"
    git clone "$url" "$BLUE/$dir"
    [ -z "$patch" ] && return 0
    git -C "$BLUE/$dir" checkout --quiet "$base"
    git -C "$BLUE/$dir" apply "$patch"
    echo "patched onto $base"
}

tree SameBoy       https://github.com/LIJI32/SameBoy.git                  213a12c "$HERE/verify/sameboy.patch"
tree gambatte-core https://github.com/pokemon-speedrunning/gambatte-core.git 5a41a68 "$HERE/verify/tas/gambatte.patch"
tree pokered       https://github.com/pret/pokered.git                    HEAD
tree jitboy        https://github.com/sysprog21/jitboy.git                HEAD

say "SameBoy tester"
make -C "$BLUE/SameBoy" -j"$J" tester
test -x "$BLUE/SameBoy/build/bin/tester/sameboy_tester"

say "libgambatte"
( cd "$BLUE/gambatte-core/libgambatte" && scons -j"$J" )
test -f "$BLUE/gambatte-core/libgambatte/libgambatte.a"

say "rs-pokegb, its harness and the gambatte driver"
"$HERE/verify/build.sh"
"$HERE/verify/tas/build.sh"

# The workspace notes live outside every repo, so this repo carries the copy.
if [ ! -f "$BLUE/CLAUDE.md" ]; then
    cp "$HERE/tools/workspace-CLAUDE.md" "$BLUE/CLAUDE.md"
    say "installed $BLUE/CLAUDE.md from the copy in this repo"
fi

# rom.gb next to the binary is what every loop opens.
[ -e "$HERE/rom.gb" ] || ln -s ../pokemon_blue.gb "$HERE/rom.gb"

say "files that no repo can carry"
missing=0
for f in pokemon_blue.gb cgb_agb_boot.bin mrwint-pokemonblue.bk2 casualpokeplayer-pokemonblue-geg.bk2; do
    if [ -e "$BLUE/$f" ]; then
        printf '  ok      %s\n' "$f"
    else
        printf '  MISSING %s\n' "$f"
        missing=1
    fi
done

if [ "$missing" -ne 0 ]; then
    cat <<'EOF'

Copy those from the old machine, then verify with:
    verify/run.sh ~/blue/SameBoy                 # DMG tape
    verify/sgb.sh        ~/blue/SameBoy
    verify/tas/replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
    verify/tas/deep.sh   ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
EOF
    exit 1
fi

say "done -- now prove it moved intact"
cat <<'EOF'
    verify/run.sh ~/blue/SameBoy
    verify/sgb.sh ~/blue/SameBoy
    verify/tas/replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
    verify/tas/deep.sh   ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
    MOVIE=geg verify/tas/replay.sh ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin
    MOVIE=geg verify/tas/deep.sh   ~/blue/pokemon_blue.gb ~/blue/cgb_agb_boot.bin

All six must print PASS and "summary matches".  If they do, the move is exact:
the expected files pin every number, so a machine that differs fails.  Do not
leave sgb.sh out -- it is the only one of the six that can see a colour.
EOF
