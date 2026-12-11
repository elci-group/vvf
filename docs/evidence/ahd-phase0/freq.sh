#!/bin/bash
# AHD P0 follow-up: core clocks during decode alone (A) and with the 135-stream GPU probe (G1).
# A power limit lowers clocks; cache/memory contention lowers work per cycle at the same clocks.
cd /home/sal/vvf
D=docs/evidence/ahd-phase0; A=target/ahd; R=target/rt30; B=$A/vvf-b0; P=$A/release/examples/ahd_probe; F=$R/full/4k30-g.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { t0=$(date +%s); while [ $(pkg) -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 240 ]; do sleep 5; done; }
fs() { while true; do echo "P $(cat /sys/devices/system/cpu/cpu{0..3}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') E $(cat /sys/devices/system/cpu/cpu{4..11}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') G $(cat /sys/class/drm/card1/gt_act_freq_mhz)"; sleep 0.5; done; }
for c in A G1 G1 A; do
  cool; pp=""
  if [ $c = G1 ]; then rm -f $D/probe-run.txt; $P --streams 135 --seconds 40 --log $D/probe-run.txt >/dev/null 2>&1 & pp=$!; until [ -s $D/probe-run.txt ]; do sleep 0.1; done; fi
  fs > $A/fs.txt & fp=$!
  s=$(date +%s.%N); /usr/bin/env VVF_PROGRESSIVE=1 $B decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer > /dev/null; e=$(date +%s.%N)
  kill $fp; [ -n "$pp" ] && { kill $pp; wait $pp 2>/dev/null; }
  awk -v c=$c -v t=$(echo "$e-$s" | bc) '{p+=$2; e+=$4; g+=$6; n++} END {printf "%s fps=%.2f P_core_MHz=%.0f E_core_MHz=%.0f gpu_MHz=%.0f samples=%d\n", c, 720/t, p/n, e/n, g/n, n}' $A/fs.txt
done
