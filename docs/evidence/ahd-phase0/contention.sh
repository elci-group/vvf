#!/bin/bash
# VVF-AHD-001 Phase 0: does a busy iGPU cost the CPU decoder more than it could add?
# Runs the frozen decoder (8 workers, progressive) on the 30 s 4K clip into pacer:
#   A  = alone
#   G1 = with the GPU probe at 135 streams (one 4K window's bricks; the T01 case)
#   G8 = with the GPU probe at 1080 streams, workgroup 8 (iGPU saturated)
# For each run it records the decode's fps, the GPU probe's pixels over the same interval,
# and the battery discharge power (system power; the laptop is on battery). Cool start at
# <= 55 C (idle is ~53 C on battery), or 240 s at most. Also records idle power and the probe alone.
cd /home/sal/vvf
D=docs/evidence/ahd-phase0; A=target/ahd; R=target/rt30
B=$A/vvf-b0; P=$A/release/examples/ahd_probe; F=$R/full/4k30-g.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
now() { date +%s.%N; }
cool() { local t0=$(date +%s); while [ $(pkg) -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 240 ]; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
# battery power sampler: epoch microwatts gpu_mhz
sampler() { while true; do echo "$(now) $(cat /sys/class/power_supply/BAT0/power_now) $(cat /sys/class/drm/card1/gt_act_freq_mhz)"; sleep 0.5; done; }
# mean power (W) and mean GPU MHz over [s,e] from a sampler file
pw() { awk -v s=$2 -v e=$3 '$1>=s && $1<=e {p+=$2; f+=$3; n++} END {if (n) printf "power_W=%.2f gpu_mhz=%.0f samples=%d", p/n/1e6, f/n, n; else printf "power_W=na"}' $1; }
# GPU pixels decoded in [s,e] from a probe log (each line: end-of-dispatch epoch, pixels)
gpx() { awk -v s=$2 -v e=$3 '$1>=s && $1<=e {p+=$2} END {printf "%.0f", p}' $1; }

sampler > $D/power-samples.txt & SP=$!
trap "kill $SP 2>/dev/null" EXIT
echo "== env $(date -Is) battery=$(cat /sys/class/power_supply/BAT0/capacity)% status=$(cat /sys/class/power_supply/BAT0/status) profile=$(cat /sys/firmware/acpi/platform_profile) pl1_mmio_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_0_power_limit_uw) pl2_mmio_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_1_power_limit_uw)"
echo "decoder=$(sha256sum $B | cut -c1-16) file=$(stat -c %s $F) tree=$(git rev-parse --short HEAD)+diff:$(git diff | sha256sum | cut -c1-16)"

echo "== idle power $(cool) pkg=$(pkg)C"
s=$(now); sleep 15; e=$(now); echo "idle $(pw $D/power-samples.txt $s $e)"

probe_alone() { # label streams workgroup
  echo "probe_$1 $(cool) start_C=$(pkg)"
  rm -f $D/probe-$1-alone.txt
  $P --streams $2 --workgroup $3 --seconds 25 --log $D/probe-$1-alone.txt > $D/probe-$1-alone.out 2>&1
  local s=$(head -1 $D/probe-$1-alone.txt | cut -d' ' -f1) e=$(tail -1 $D/probe-$1-alone.txt | cut -d' ' -f1)
  echo "probe_$1 alone end_C=$(pkg) gpu_px_per_s=$(awk -v s=$s -v e=$e 'NR>1 {p+=$2} END {printf "%.0f", p/(e-s)}' $D/probe-$1-alone.txt) $(pw $D/power-samples.txt $s $e) | $(grep ^gpu $D/probe-$1-alone.out)"
}
echo "== GPU probe alone"
probe_alone g1 135 1
probe_alone g8 1080 8

run() { # label [streams workgroup]
  local w=$(cool) tc=$(pkg) pp="" ld=$(cut -d' ' -f1 /proc/loadavg)
  if [ -n "$2" ]; then
    rm -f $D/probe-run.txt
    $P --streams $2 --workgroup $3 --seconds 40 --log $D/probe-run.txt > /dev/null 2>&1 & pp=$!
    until [ -s $D/probe-run.txt ]; do sleep 0.1; done   # GPU is now dispatching
  fi
  local s=$(now)
  local p=$( /usr/bin/time -o $A/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $B decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer )
  local e=$(now)
  local g=0
  if [ -n "$pp" ]; then kill $pp; wait $pp 2>/dev/null; g=$(gpx $D/probe-run.txt $s $e); fi
  local fps=$(echo "720 / ($e - $s)" | bc -l)
  printf "%s load=%s start_C=%s %s wall=%s user=%s rss_mib=%s end_C=%s decode_fps=%.2f gpu_px=%s gpu_uhd_fe_per_s=%.3f %s | %s\n" \
    $1 $ld $tc $w $(cut -d' ' -f1 $A/pt.txt) $(cut -d' ' -f2 $A/pt.txt) $(( $(cut -d' ' -f3 $A/pt.txt) / 1024 )) $(pkg) $fps $g \
    $(echo "$g / 8294400 / ($e - $s)" | bc -l) "$(pw $D/power-samples.txt $s $e)" "$p"
}
echo "== decode A / G1 / G8, cool start, two mirrored cycles"
for order in "A G1 G8" "G8 G1 A" "A G1 G8" "G8 G1 A"; do
  for c in $order; do
    case $c in
      A) run A ;;
      G1) run G1 135 1 ;;
      G8) run G8 1080 8 ;;
    esac
  done
done
echo "EXIT $(date -Is)"
