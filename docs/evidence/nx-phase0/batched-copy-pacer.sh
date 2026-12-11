#!/bin/bash
# Batched copy spans, wall time from a cool start: progressive 4K 128-frame decode (RT30 file),
# 8 workers, into pacer (no hashing in the timed path). Before each run: no weft process, and the
# package <= 50 C (at most 15 min). ABBA order, 6 runs per binary.
S=/tmp/claude-1000/s/200364233588/scratchpad; R=/home/sal/vvf/target/rt30; F=$R/full/4k-g.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 900 ]; }; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
run() {
  local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
  local p=$( /usr/bin/time -o $S/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $2 decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer )
  echo "$1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $S/pt.txt) user=$(cut -d' ' -f2 $S/pt.txt) rss_mib=$(( $(cut -d' ' -f3 $S/pt.txt) / 1024 )) end_C=$(pkg) | $p"
}
echo "== start $(date +%T) pkg=$(pkg)C load=$(cut -d' ' -f1 /proc/loadavg)"
for order in "base new" "new base" "base new" "new base" "base new" "new base"; do
  for b in $order; do run "$b" $S/vvf-$b; done
done
echo "== done $(date +%T)"
