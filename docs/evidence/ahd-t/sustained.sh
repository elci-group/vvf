#!/bin/bash
# AHD-T Phase 0: does alternating CPU and GPU decoding beat the CPU alone, sustained?
# Idealised: CPU and GPU work are counted as fully transferable and switching is free, so a
# gain here is an upper bound. Each configuration runs DUR seconds from a cool start (<= 55 C; the package idles at 53-56 C while the battery charges).
#   A    CPU decodes continuously (128-frame 128² clip, looped)
#   G    GPU alone (brick_gpu, whole span, 505 lanes, lockstep)
#   C    both at once
#   T1   alternate: 1 CPU decode (~2.8 s), then GPU for 0.7 s   (80/20, ~3.5 s period)
#   R1   as T1, but the CPU rests 0.7 s and the GPU stays idle  (CPU-only duty cycle)
#   T4   alternate: 4 CPU decodes (~11 s), then GPU for 2.8 s   (80/20, ~14 s period)
#   R4   as T4 with rest instead of GPU
cd /home/sal/vvf
D=docs/evidence/ahd-t; A=target/ahd; R=target/rt30
B=$A/vvf-b0; G=$A/release/examples/brick_gpu; F=$A/4k-e128.vvf
DUR=${DUR:-360}
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
now() { date +%s.%N; }
cool() { local t0=$(date +%s); while [ $(pkg) -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 300 ]; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
# 1 Hz: epoch, pkg C, mean P MHz, mean E MHz, GPU MHz, battery discharge W (0 on mains), mains online
mon() { while true; do echo "$(now) $(pkg) $(cat /sys/devices/system/cpu/cpu{0..3}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') $(cat /sys/devices/system/cpu/cpu{4..11}/cpufreq/scaling_cur_freq | awk '{s+=$1} END {print s/NR/1000}') $(cat /sys/class/drm/card1/gt_act_freq_mhz) $(awk '{printf "%.2f", $1/1e6}' /sys/class/power_supply/BAT0/power_now) $(cat /sys/class/power_supply/AC0/online)"; sleep 1; done; }
cpu_decode() { # one 128-frame decode; logs "end_epoch frames" to $1
  /usr/bin/env VVF_PROGRESSIVE=1 $B decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer > /dev/null && echo "$(now) 128" >> $1
}
gpu_start() { # $1 gate file ("" = ungated); returns once the GPU is verified and waiting/running
  rm -f $A/tg.txt $A/to.txt
  $G $F --window 0 --batch 1 --repeats 100000 --log $A/tg.txt ${1:+--gate $1} > $A/to.txt 2>&1 & GP=$!
  until grep -q "^exactness\|^Error" $A/to.txt 2>/dev/null; do sleep 0.1; done
  grep -q "frame_hashes_wrong=0/" $A/to.txt || { echo "GPU verify failed: $(cat $A/to.txt)"; exit 1; }
}
report() { # label start end
  local s=$2 e=$3 el=$(echo "$3 - $2" | bc -l)
  local cf=$(awk -v s=$s -v e=$e '$1>=s && $1<=e {f+=$2} END {printf "%d", f}' $A/tc.txt 2>/dev/null)
  local gp=$(awk -v s=$s -v e=$e '$1>=s && $1<=e {p+=$2} END {printf "%.0f", p}' $A/tg.txt 2>/dev/null)
  # fps in the first and last minute, to show any sustained decline
  local f1=$(awk -v s=$s '$1>=s && $1<=s+60 {f+=$2} END {printf "%.2f", f/60}' $A/tc.txt 2>/dev/null)
  local fl=$(awk -v e=$e '$1>=e-60 && $1<=e {f+=$2} END {printf "%.2f", f/60}' $A/tc.txt 2>/dev/null)
  local m=$(awk -v s=$s -v e=$e '$1>=s && $1<=e {t+=$2; p+=$3; q+=$4; g+=$5; w+=$6; a+=$7; n++; if ($2>mx) mx=$2} END {printf "pkg_mean=%.0fC pkg_max=%dC P_MHz=%.0f E_MHz=%.0f gpu_MHz=%.0f battery_W=%.2f mains=%.2f", t/n, mx, p/n, q/n, g/n, w/n, a/n}' $A/tm.txt)
  printf "%s seconds=%.0f cpu_fps=%.2f gpu_fe_per_s=%.2f total=%.2f cpu_fps_first_min=%s cpu_fps_last_min=%s %s\n" \
    $1 $el $(echo "${cf:-0} / $el" | bc -l) $(echo "${gp:-0} / 8294400 / $el" | bc -l) $(echo "(${cf:-0} + ${gp:-0} / 8294400) / $el" | bc -l) "$f1" "$fl" "$m"
}
run() { # label
  local w=$(cool) c=$(pkg); rm -f $A/tc.txt $A/tg.txt; touch $A/tc.txt $A/tg.txt; GP=""
  local gate=$A/gate; rm -f $gate
  case $1 in G|C) gpu_start "" ;; T1|T4) gpu_start $gate ;; esac
  mon > $A/tm.txt & local mp=$!
  local s=$(now) end=$(( $(date +%s) + DUR ))
  case $1 in
    A|C) while [ $(date +%s) -lt $end ]; do cpu_decode $A/tc.txt; done ;;
    G)   sleep $DUR ;;
    T1|R1|T4|R4)
      local n=1 rest=0.7; case $1 in T4|R4) n=4; rest=2.8 ;; esac
      while [ $(date +%s) -lt $end ]; do
        for i in $(seq $n); do cpu_decode $A/tc.txt; done
        [ ${1:0:1} = T ] && touch $gate; sleep $rest; rm -f $gate
      done ;;
  esac
  local e=$(now)
  kill $mp; wait $mp 2>/dev/null
  [ -n "$GP" ] && { kill $GP; wait $GP 2>/dev/null; }
  echo "$(report $1 $s $e) start_C=$c $w"
  cp $A/tm.txt $D/monitor-$1.txt; cp $A/tc.txt $D/cpu-$1.txt; cp $A/tg.txt $D/gpu-$1.txt
}
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) battery=$(cat /sys/class/power_supply/BAT0/capacity)% profile=$(cat /sys/firmware/acpi/platform_profile) pl1_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_0_power_limit_uw) pl2_uw=$(cat /sys/class/powercap/intel-rapl-mmio:0/constraint_1_power_limit_uw) DUR=$DUR"
echo "decoder=$(sha256sum $B | cut -c1-16) gpu=$(sha256sum $G | cut -c1-16)"
for c in ${CONFIGS:-A G C T1 R1 T4 R4 A}; do
  b=$(cat /sys/class/power_supply/BAT0/capacity)
  [ $(cat /sys/class/power_supply/AC0/online) = 0 ] && [ $b -lt 12 ] && { echo "STOP battery=$b% before $c"; break; }
  run $c
done
echo "EXIT $(date -Is)"
