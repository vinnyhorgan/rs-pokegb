#!/usr/bin/env bash
T=/home/dvh/blue/SameBoy/build/bin/tester/sameboy_tester
TAS=/home/dvh/blue/rs-pokegb/verify/tas/wr.txt
N=0
for o in $(seq $1 $3 $2); do
  ( env -u SB_TAS_CLOCK SB_TAS=$TAS SB_TAS_OFFSET=$o SB_TRACE=p$o.txt SB_TRACE_EVERY=4 \
      $T --agb --length ${4:-70} rom.gb >/dev/null 2>&1
    python3 path.py $o p$o.txt; rm -f p$o.txt ) &
  N=$((N+1)); if [ $((N%8)) = 0 ]; then wait; fi
done
wait
