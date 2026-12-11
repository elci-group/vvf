#!/bin/bash
# VVF-DME-001 follow-up 3 (2026-12-11 night, vvf-dme4): measured brick estimates (18 B/px state,
# parse peak x5/4), calibration prior 1.5, dynamic starting at what a green host can give,
# play buffer leasing, retained memory reused in admission (calibration only at the resident high-water).
# Follow-up 2 (vvf-dme3, 19:54-20:25) was stopped: another session's encodes overlapped it.
#   X. exactness: decode 4k30-g under dynamic (RGBV hash)
#   Y. play: `vvf play --memory-envelope dynamic --full-resolution` with a stand-in player that
#      takes nothing for 20 s, then hashes the frames: the buffer must hold at the envelope
#   L. ladder 4k30-g, cool start: none M0 M2 M4 M6 dyn, ROUNDS rounds (order reversed every other)
#   P. dynamic envelope in a MemoryHigh=700M cgroup, no swap, 180 s guard
cd /home/sal/vvf
D=target/dme; R=target/rt30; E=docs/evidence/dme
NEW=$D/vvf-dme4; F30=$R/full/4k30-g.vvf
ROUNDS=${ROUNDS:-5}; PHASES=${PHASES:-XYLP}
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
ac() { cat /sys/class/power_supply/AC*/online; }
# Timed runs wait for mains (the charger dropped out repeatedly on 2026-12-11) and a cool package.
# Another session's decode, encode, player or build running: wait (other sessions shared the machine).
busy() { pgrep -af 'vvf |ffplay|ffmpeg|brick_gpu|cargo|rustc|weft' | grep -v -e '^30529 ' -e pgrep -e claude -e target/dme -e d3- | grep -q .; }
cool() { local t0=$(date +%s); while busy; do sleep 10; t0=$(date +%s); done; while [ "$(ac)" != 1 ] || busy || pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 600 ]; }; do sleep 3; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
others() { pgrep -af 'vvf|brick_gpu|cargo|rustc|ffplay|ffmpeg' | grep -v -e target/dme -e pgrep -e d3- -e claude -e slow-player -e '^30529 ' | cut -c1-80 | tr '\n' ';'; }
extra() { case $1 in none) ;; dyn) echo "--memory-envelope dynamic" ;; M*) echo "--memory-envelope $(( 512 + 256 * ${1#M} ))MiB" ;; esac; }
run() {
  local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
  local p=$( /usr/bin/time -o $D/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 \
      --max-output-bytes 8589934592 $(extra $1) 2> $D/err.txt | $R/tools/pacer )
  echo "$1 at=$(date +%T) ac=$(ac) start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $D/t.txt) user=$(cut -d' ' -f2 $D/t.txt) rss_mib=$(( $(cut -d' ' -f3 $D/t.txt) / 1024 )) end_C=$(pkg) | $p | $(grep -o 'dme .*' $D/err.txt | sed 's/^dme //') | others=$(others)"
}
echo "== start $(date -Is) head=$(git rev-parse --short HEAD) new=$(sha256sum $NEW | cut -c1-16) ac=$(cat /sys/class/power_supply/AC*/online) bat=$(cat /sys/class/power_supply/BAT0/capacity)% $(grep MemAvailable /proc/meminfo | tr -s ' ')"
if [[ $PHASES == *X* ]]; then
  h=$(/usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 --max-output-bytes 8589934592 --memory-envelope dynamic 2>$D/err.txt | tee >(tail -c +25 | sha256sum | cut -c1-16 > $D/frames-hash.txt) | sha256sum | cut -c1-16)
  sleep 2
  echo "== X. 4k30-g dyn $h (want 60e02026d96e893e) frames-only=$(cat $D/frames-hash.txt) | $(grep -o 'dme .*' $D/err.txt)"
fi
if [[ $PHASES == *Y* ]]; then
  echo "== Y. play under the envelope, full resolution, player idle 20 s $(date +%T)"
  cool > /dev/null; rm -f $D/play-hash.txt
  /usr/bin/time -o $D/t.txt -f "%e %U %M" /usr/bin/env SLOW_PLAYER_DELAY=20 SLOW_PLAYER_OUT=$D/play-hash.txt \
    $NEW play $F30 --memory-envelope dynamic --full-resolution --player $E/slow-player.sh 2> $D/play-err.txt
  echo "  exit=$? wall=$(cut -d' ' -f1 $D/t.txt) play_rss_mib=$(( $(cut -d' ' -f3 $D/t.txt) / 1024 )) hash=$(cat $D/play-hash.txt) (want frames-only above)"
  grep -E 'dme|played|playing|buffer' $D/play-err.txt | cut -c1-600 | sed 's/^/  /'
fi
if [[ $PHASES == *L* ]]; then
  echo "== L. ladder 4k30-g, cool start $(date +%T)"
  read -ra order <<< "${ORDER:-none M0 M2 M4 M6 dyn}"
  for ((r = 0; r < ROUNDS; r++)); do
    if (( r % 2 )); then seq=$(printf '%s\n' "${order[@]}" | tac); else seq="${order[*]}"; fi
    for c in $seq; do run $c; done
  done
fi
if [[ $PHASES == *P* ]]; then
  echo "== P. dynamic envelope in a MemoryHigh=700M cgroup, no swap $(date +%T)"
  rm -f $D/pressure-log.txt; cool > /dev/null; t0=$(date +%s.%N)
  h=$(timeout 180 systemd-run --user --scope --quiet -p MemoryHigh=700M -p MemorySwapMax=0 \
      /usr/bin/env VVF_PROGRESSIVE=1 $NEW decode $F30 -o - --workers 8 --max-output-bytes 8589934592 \
      --memory-envelope dynamic --dme-log $D/pressure-log.txt 2>$D/err.txt | sha256sum | cut -c1-16)
  echo "  4k30-g in cgroup: $h (want 60e02026d96e893e) wall=$(echo "$(date +%s.%N) - $t0" | bc -l | cut -c1-6) | $(grep -o 'dme .*' $D/err.txt)"
  awk '{print $6}' $D/pressure-log.txt | sort | uniq -c | sed 's/^/  pressure samples: /'
  cp $D/pressure-log.txt $E/pressure-log-d3.txt
fi
echo "== done $(date +%T)"
