#!/bin/bash
# VVF-DME-001 D2 measurement (CPU only; the iGPU stays idle).
#   X. exactness: envelope decodes hash to the known source-exact RGBV hashes
#   L. memory ladder, 4K 128 frames (4k-g), cool start (package <= 50 C):
#      base = frozen pre-DME binary, VVF_PROGRESSIVE=1 (ahead 1)
#      none = DME binary, VVF_PROGRESSIVE=1 (ahead 1, no envelope: the default path)
#      M0..M10 = --memory-envelope 512MiB..3GiB (256 MiB steps), up to 4 windows ahead
#      dyn = --memory-envelope dynamic
#      ROUNDS rounds, order reversed every other round
#   S. sustained 30 s 4K (4k30-g, 720 frames), cool start: none vs dyn, ABBA x REPS_S/2
#   P. pressure: dynamic envelope inside a user cgroup with MemoryHigh=PRESSURE_HIGH
cd /home/sal/vvf
D=target/dme; R=target/rt30; E=docs/evidence/dme
NEW=$D/vvf-dme; BASE=$D/vvf-base
F4=$R/full/4k-g.vvf; F30=$R/full/4k30-g.vvf
ROUNDS=${ROUNDS:-3}; REPS_S=${REPS_S:-6}; PHASES=${PHASES:-XLSP}; PRESSURE_HIGH=${PRESSURE_HIGH:-700M}
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 600 ]; }; do sleep 3; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
others() { pgrep -af 'vvf|brick_gpu|cargo|rustc' | grep -v -e target/dme -e pgrep -e d2-measure -e claude | cut -c1-80 | tr '\n' ';'; }
args() { # config -> binary and extra arguments
  case $1 in
    base) echo "$BASE" ;;
    none) echo "$NEW" ;;
    dyn)  echo "$NEW --memory-envelope dynamic" ;;
    M*)   local t=${1#M}; echo "$NEW --memory-envelope $(( 512 + 256 * t ))MiB" ;;
  esac
}
run() { # config file
  local a=($(args $1)); local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
  local p=$( /usr/bin/time -o $D/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 ${a[0]} decode $2 -o - --workers 8 \
      --max-output-bytes 8589934592 "${a[@]:1}" 2> $D/err.txt | $R/tools/pacer )
  local dme=$(grep -o 'dme .*' $D/err.txt | sed 's/^dme //')
  echo "$1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $D/t.txt) user=$(cut -d' ' -f2 $D/t.txt) rss_mib=$(( $(cut -d' ' -f3 $D/t.txt) / 1024 )) end_C=$(pkg) | $p | $dme | others=$(others)"
}
echo "== start $(date -Is) head=$(git rev-parse --short HEAD) new=$(sha256sum $NEW | cut -c1-16) base=$(sha256sum $BASE | cut -c1-16)"
echo "   $(uname -r) $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2) power=$(cat /sys/class/power_supply/AC*/online 2>/dev/null || echo ?) $(grep -E 'MemTotal|MemAvailable' /proc/meminfo | tr -s ' ' | tr '\n' ' ')"
if [[ $PHASES == *X* ]]; then
  echo "== X. exactness $(date +%T) (want 4k-g 921f3bf2750765c8, 4k30-g 60e02026d96e893e)"
  for c in M0 M10 dyn; do
    a=($(args $c))
    h=$(/usr/bin/env VVF_PROGRESSIVE=1 ${a[0]} decode $F4 -o - --workers 8 --max-output-bytes 8589934592 "${a[@]:1}" 2>$D/err.txt | sha256sum | cut -c1-16)
    echo "  4k-g $c $h | $(grep -o 'dme .*' $D/err.txt | cut -c1-200)"
  done
  a=($(args dyn))
  h=$(/usr/bin/env VVF_PROGRESSIVE=1 ${a[0]} decode $F30 -o - --workers 8 --max-output-bytes 8589934592 "${a[@]:1}" 2>$D/err.txt | sha256sum | cut -c1-16)
  echo "  4k30-g dyn $h | $(grep -o 'dme .*' $D/err.txt | cut -c1-200)"
fi
if [[ $PHASES == *L* ]]; then
  echo "== L. ladder 4k-g, cool start $(date +%T)"
  order=(base none M0 M1 M2 M3 M4 M5 M6 M7 M8 M9 M10 dyn)
  for ((r = 0; r < ROUNDS; r++)); do
    if (( r % 2 )); then seq=$(printf '%s\n' "${order[@]}" | tac); else seq="${order[*]}"; fi
    for c in $seq; do run $c $F4; done
  done
fi
if [[ $PHASES == *S* ]]; then
  echo "== S. sustained 4k30-g, cool start $(date +%T)"
  for ((r = 0; r < REPS_S / 2; r++)); do
    if (( r % 2 )); then seq="dyn none"; else seq="none dyn"; fi
    for c in $seq; do run $c $F30; done
  done
fi
if [[ $PHASES == *P* ]]; then
  echo "== P. pressure: dynamic envelope in a cgroup, MemoryHigh=$PRESSURE_HIGH $(date +%T)"
  rm -f $D/pressure-log.txt
  cool > /dev/null
  h=$(systemd-run --user --scope --quiet -p MemoryHigh=$PRESSURE_HIGH -p MemorySwapMax=0 \
      /usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 --max-output-bytes 8589934592 \
      --memory-envelope dynamic --dme-log $D/pressure-log.txt 2>$D/err.txt | sha256sum | cut -c1-16)
  echo "  4k30-g in cgroup: $h (want 60e02026d96e893e) | $(grep -o 'dme .*' $D/err.txt) | $(grep -v '^dme' $D/err.txt | tail -2 | tr '\n' ' ')"
  awk '{print $3, $6}' $D/pressure-log.txt | sort | uniq -c | sort -rn | head -5 | sed 's/^/  held+pressure: /'
  cp $D/pressure-log.txt $E/pressure-log.txt
fi
echo "== done $(date +%T)"
