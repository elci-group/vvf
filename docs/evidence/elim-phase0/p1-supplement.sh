#!/bin/bash
# VVF-ELIM-001 P1: supplementary cool-start pacer runs replacing runs overlapped by other sessions'
# load in p1-measure.txt (D1 runs 5-7, D2 run 3). Same gate: package <= 50 C (15 min cap), no weft.
# Each line now also gets its start time; target/nx/othervvf2.txt logs other vvf processes.
N=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 900 ]; }; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
run() {
  local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg); local t=$(date +%T)
  local p=$( /usr/bin/time -o $N/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $2 decode $3 -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | $R/tools/pacer )
  echo "$t $1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $N/pt.txt) user=$(cut -d' ' -f2 $N/pt.txt) rss_mib=$(( $(cut -d' ' -f3 $N/pt.txt) / 1024 )) end_C=$(pkg) | $p"
}
echo "== S1. 4K 128 f $(date +%T)"
for order in "inplace base" "base inplace"; do for b in $order; do run "$b" $N/vvf-$b $R/full/4k-g.vvf; done; done
echo "== S2. 4K 30 s $(date +%T)"
run "inplace/no-programme" $N/vvf-inplace $N/4k30-np.vvf
run "base/g" $N/vvf-base $R/full/4k30-g.vvf
run "inplace/g" $N/vvf-inplace $R/full/4k30-g.vvf
echo "== done $(date +%T)"
