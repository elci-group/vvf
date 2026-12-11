#!/bin/bash
# VVF-ELIM-001 P1: the RT30 §4a condition (hot, back to back, no cooling) for the three 30 s configurations,
# rotated so each meets the same heat: b i n / i n b / n b i. Progressive, 8 workers, into pacer.
N=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
run() {
  local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg); local t=$(date +%T)
  local p=$( /usr/bin/time -o $N/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $2 decode $3 -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | $R/tools/pacer )
  echo "$t $1 start_C=$tc load=$l wall=$(cut -d' ' -f1 $N/pt.txt) user=$(cut -d' ' -f2 $N/pt.txt) rss_mib=$(( $(cut -d' ' -f3 $N/pt.txt) / 1024 )) end_C=$(pkg) | $p"
}
echo "== hot 30 s $(date +%T) pkg=$(pkg)C weft=$(pgrep -x weft >/dev/null && echo yes || echo no)"
for order in "b i n" "i n b" "n b i"; do
  for c in $order; do
    case $c in
      b) run "base/g" $N/vvf-base $R/full/4k30-g.vvf ;;
      i) run "inplace/g" $N/vvf-inplace $R/full/4k30-g.vvf ;;
      n) run "inplace/no-programme" $N/vvf-inplace $N/4k30-np.vvf ;;
    esac
  done
done
echo "== done $(date +%T)"
