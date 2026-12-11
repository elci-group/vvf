#!/bin/bash
# VVF-AHD-002 G0: where do the iGPU brick decoder's 4.2 µs per pixel per lane go?
# Imbalance (slowest lane per dispatch), footprint (state leaving the caches) or the serial chain.
# Every run is exact-checked first. Window 0 of the 128² 4K clip, lockstep (one frame per dispatch).
cd /home/sal/vvf
D=docs/evidence/ahd-002-g0; A=target/ahd
G=$A/release/examples/brick_gpu; F=$A/4k-e128.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
cool() { local t0=$(date +%s); while [ $(pkg) -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 180 ]; do sleep 5; done; }
g() { # label, args...
  local label=$1; shift; cool
  local c=$(pkg) gmhz=$(cat /sys/class/drm/card1/gt_max_freq_mhz)
  local r=$($G $F --repeats 3 "$@" 2>&1 | grep -E "^(gpu|exactness|file|Error)" | tr '\n' ' ')
  echo "$label start_C=$c ac=$(cat /sys/class/power_supply/AC0/online) | $r"
}
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) battery=$(cat /sys/class/power_supply/BAT0/capacity)% pl1_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_0_power_limit_uw) gpu=$(sha256sum $G | cut -c1-16)"
# 1. Baseline, with counters and per-brick CPU times.
g natural505 --cpu --costs $D/costs-natural.txt
python3 $D/rank.py $D/costs-natural.txt $D | tee $D/rank.txt
H=$(cat $D/lane-H.txt); M=$(cat $D/lane-M.txt); L=$(cat $D/lane-L.txt)
# 2. Equal work in every lane: the same brick N times. Flat µs/px as N grows = no contention.
for N in 1 8 32 128 505; do g rep-M-x$N --select ${M}x$N; done
for N in 1 8 128 505; do g rep-H-x$N --select ${H}x$N; done
for N in 8 505; do g rep-L-x$N --select ${L}x$N; done
# 3. Different work, same lane count: 50 heaviest, median and lightest lanes.
for s in heavy50 median50 light50; do g $s --select-file $D/sel-$s.txt; done
# 4. Footprint: zero flags as bits (state 86 -> 24 KiB per lane), and untouched padding.
g natural505-pack --pack-zeros
g rep-M-x505-pack --pack-zeros --select ${M}x505
g rep-M-x8-pack --pack-zeros --select ${M}x8
g rep-M-x8-pad1024 --state-pad 1024 --select ${M}x8
g natural505-pad64 --state-pad 64
echo "EXIT $(date -Is)"
