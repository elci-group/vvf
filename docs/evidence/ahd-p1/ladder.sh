#!/bin/bash
# AHD P1: real brick decoder on the iGPU, lockstep (one frame per dispatch), by lane count.
cd /home/sal/vvf
G=target/ahd/release/examples/brick_gpu
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
echo "== $(date -Is) battery=$(cat /sys/class/power_supply/BAT0/capacity)% $(cat /sys/class/power_supply/BAT0/status)"
for f in target/ahd/4k-e128.vvf target/ahd/4k-e256.vvf; do
  for n in 8 32 128 510; do
    [ $f = target/ahd/4k-e256.vvf ] && [ $n = 510 ] && n=135
    echo "-- $f lanes<=$n pkg=$(pkg)C"
    timeout 900 $G $f --window 0 --lanes $n --batch 1 --repeats 3 2>&1 | grep -E "^(file|exact|gpu|Error)"
  done
done
for wg in 8 32; do
  echo "-- e128 510 lanes workgroup $wg pkg=$(pkg)C"
  timeout 900 $G target/ahd/4k-e128.vvf --window 0 --batch 1 --repeats 3 --workgroup $wg 2>&1 | grep -E "^(exact|gpu|Error)"
done
echo "-- e128 both windows (1020 lanes) pkg=$(pkg)C"
timeout 900 $G target/ahd/4k-e128.vvf --all --batch 1 --repeats 2 2>&1 | grep -E "^(file|exact|gpu|Error)"
echo "-- CPU reference, one thread, e128 window 0 (unpinned)"
timeout 900 $G target/ahd/4k-e128.vvf --window 0 --lanes 64 --batch 1 --repeats 1 --cpu 2>&1 | grep -E "^cpu"
