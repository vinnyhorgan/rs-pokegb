#!/bin/sh
# libgambatte here is pokemon-speedrunning/gambatte-core, the core BizHawk ships.
#   git clone --depth 1 https://github.com/pokemon-speedrunning/gambatte-core
#   cd gambatte-core/libgambatte && scons
here=$(cd "$(dirname "$0")" && pwd)
GB=${GAMBATTE:-$here/../../../gambatte-core}
exec g++ -O2 -std=c++11 -DHAVE_STDINT_H \
    -I"$GB/libgambatte/include" -I"$GB/common" \
    -o "$here/gbdrv" "$here/gbdrv.cpp" "$GB/libgambatte/libgambatte.a" -lz
