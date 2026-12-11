#!/bin/bash
# VVF-DME-001 D2 follow-up, after calibrated admission (optional windows checked at
# ledger estimate x measured resident/ledger ratio, prior 2.0):
#   X. exactness: 4k30-g under the dynamic envelope
#   L. 30 s 4K ladder (4k30-g, 12 windows), cool start: none, M0 M2 M4 M6 M8 (512 MiB..2.5 GiB), dyn;
#      ROUNDS rounds, order reversed every other round
#   P. pressure: dynamic envelope inside a user cgroup, MemoryHigh=700M, no swap, 180 s guard
cd /home/sal/vvf
D=target/dme; R=target/rt30; E=docs/evidence/dme
NEW=$D/vvf-dme; F30=$R/full/4k30-g.vvf
ROUNDS=${ROUNDS:-3}; PHASES=${PHASES:-XLP}
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 600 ]; }; do sleep 3; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
others() { pgrep -af 'vvf|brick_gpu|cargo|rustc' | grep -v -e target/dme -e pgrep -e d2- -e claude | cut -c1-80 | tr '\n' ';'; }
extra() { case $1 in none) ;; dyn) echo "--memory-envelope dynamic" ;; M*) echo "--memory-envelope $(( 512 + 256 * ${1#M} ))MiB" ;; esac; }
run() { # config
  local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
  local p=$( /usr/bin/time -o $D/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 \
      --max-output-bytes 8589934592 $(extra $1) 2> $D/err.txt | $R/tools/pacer )
  echo "$1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $D/t.txt) user=$(cut -d' ' -f2 $D/t.txt) rss_mib=$(( $(cut -d' ' -f3 $D/t.txt) / 1024 )) end_C=$(pkg) | $p | $(grep -o 'dme .*' $D/err.txt | sed 's/^dme //') | others=$(others)"
}
echo "== start $(date -Is) head=$(git rev-parse --short HEAD) new=$(sha256sum $NEW | cut -c1-16) ac=$(cat /sys/class/power_supply/AC*/online) bat=$(cat /sys/class/power_supply/BAT0/capacity)% $(grep MemAvailable /proc/meminfo | tr -s ' ')"
if [[ $PHASES == *X* ]]; then
  h=$(/usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 --max-output-bytes 8589934592 --memory-envelope dynamic 2>$D/err.txt | sha256sum | cut -c1-16)
  echo "== X. 4k30-g dyn $h (want 60e02026d96e893e) | $(grep -o 'dme .*' $D/err.txt)"
fi
if [[ $PHASES == *L* ]]; then
  echo "== L. ladder 4k30-g, cool start $(date +%T)"
  order=(none M0 M2 M4 M6 M8 dyn)
  for ((r = 0; r < ROUNDS; r++)); do
    if (( r % 2 )); then seq=$(printf '%s\n' "${order[@]}" | tac); else seq="${order[*]}"; fi
    for c in $seq; do run $c; done
  done
fi
if [[ $PHASES == *P* ]]; then
  echo "== P. pressure: dynamic envelope in a cgroup, MemoryHigh=700M, no swap $(date +%T)"
  rm -f $D/pressure-log.txt; cool > /dev/null
  t0=$(date +%s.%N)
  h=$(timeout 180 systemd-run --user --scope --quiet -p MemoryHigh=700M -p MemorySwapMax=0 \
      /usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 --max-output-bytes 8589934592 \
      --memory-envelope dynamic --dme-log $D/pressure-log.txt 2>$D/err.txt | sha256sum | cut -c1-16)
  echo "  4k30-g in cgroup: $h (want 60e02026d96e893e) wall=$(echo "$(date +%s.%N) - $t0" | bc -l | cut -c1-6) | $(grep -o 'dme .*' $D/err.txt)"
  awk '{print $6}' $D/pressure-log.txt | sort | uniq -c | sed 's/^/  pressure samples: /'
  cp $D/pressure-log.txt $E/pressure-log.txt
fi
echo "== done $(date +%T)"
