#!/bin/bash
# AHD P1, on AC power: CPU-only decode rates of the 256² and 128² encodes, and what the REAL
# GPU brick decoder (brick_gpu, lockstep) costs a concurrent CPU decode.
cd /home/sal/vvf
D=docs/evidence/ahd-p1; A=target/ahd; R=target/rt30
B=$A/vvf-b0; G=$A/release/examples/brick_gpu
E128=$A/4k-e128.vvf; E256=$A/4k-e256.vvf; F30=$R/full/4k30-g.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
now() { date +%s.%N; }
cool() { local t0=$(date +%s); while [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 240 ]; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
fs() { while true; do echo "$(now) $(cat /sys/devices/system/cpu/cpu{0..3}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') $(cat /sys/devices/system/cpu/cpu{4..11}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') $(cat /sys/class/drm/card1/gt_act_freq_mhz)"; sleep 0.25; done; }
run() { # label file frames [gpu-file gpu-lanes]
  local w=$(cool) tc=$(pkg) gp="" log=$A/gl.txt out=$A/go.txt
  if [ -n "$4" ]; then
    rm -f $log $out
    $G $4 --window 0 --lanes $5 --batch 1 --repeats 1000 --log $log > $out 2>&1 & gp=$!
    until grep -q "^exactness\|^Error" $out 2>/dev/null; do sleep 0.1; done
    grep -q "frame_hashes_wrong=0/" $out || { echo "$1 GPU verify failed: $(cat $out)"; kill $gp; return; }
    until [ -s $log ]; do sleep 0.05; done
  fi
  fs > $A/fs.txt & local fp=$!
  local s=$(now)
  local p=$( /usr/bin/time -o $A/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $B decode $2 -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer )
  local e=$(now)
  kill $fp; wait $fp 2>/dev/null
  local g=0
  if [ -n "$gp" ]; then kill $gp; wait $gp 2>/dev/null; g=$(awk -v s=$s -v e=$e '$1>=s && $1<=e {p+=$2} END {printf "%.0f", p}' $log); fi
  local clk=$(awk -v s=$s -v e=$e '$1>=s && $1<=e {p+=$2; q+=$3; r+=$4; n++} END {printf "P_MHz=%.0f E_MHz=%.0f gpu_MHz=%.0f", p/n, q/n, r/n}' $A/fs.txt)
  printf "%s start_C=%s %s wall=%s user=%s rss_mib=%s end_C=%s decode_fps=%.2f gpu_px_per_s=%.0f gpu_uhd_fe_per_s=%.3f %s | %s\n" \
    $1 $tc $w $(cut -d' ' -f1 $A/pt.txt) $(cut -d' ' -f2 $A/pt.txt) $(( $(cut -d' ' -f3 $A/pt.txt) / 1024 )) $(pkg) \
    $(echo "$3 / ($e - $s)" | bc -l) $(echo "$g / ($e - $s)" | bc -l) $(echo "$g / 8294400 / ($e - $s)" | bc -l) "$clk" "$p"
}
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) battery=$(cat /sys/class/power_supply/BAT0/capacity)% $(cat /sys/class/power_supply/BAT0/status) profile=$(cat /sys/firmware/acpi/platform_profile) pl1_mmio_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_0_power_limit_uw) pl2_mmio_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_1_power_limit_uw)"
echo "decoder=$(sha256sum $B | cut -c1-16) gpu_kernel=$(sha256sum $G | cut -c1-16) tree=$(git rev-parse --short HEAD)+diff:$(git diff | sha256sum | cut -c1-16)"
echo "== 1. CPU only, 128 frames: 256² against 128² tiles"
for f in e256 e128 e128 e256 e256 e128 e128 e256; do
  case $f in e256) run A/e256 $E256 128 ;; e128) run A/e128 $E128 128 ;; esac
done
echo "== 2. 128² file, 128 frames: alone, + real GPU decoder at 32 lanes, + at a whole span (510 lanes)"
for c in A G32 G510 G510 G32 A A G32 G510 G510 G32 A; do
  case $c in A) run A/e128 $E128 128 ;; G32) run G32/e128 $E128 128 $E128 32 ;; G510) run G510/e128 $E128 128 $E128 510 ;; esac
done
echo "== 3. 30 s clip (256²): alone and + real GPU decoder at 135 lanes"
for c in A G135 G135 A; do
  case $c in A) run A/30s $F30 720 ;; G135) run G135/30s $F30 720 $E256 135 ;; esac
done
echo "EXIT $(date -Is)"
