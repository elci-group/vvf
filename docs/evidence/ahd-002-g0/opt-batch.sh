#!/bin/bash
# VVF-AHD-002 L2: exact coder and row variants (VARIANTS), baseline interleaved,
# GPU clock sampled at 4 Hz during every timed run.
cd /home/sal/vvf
G=target/ahd/release/examples/brick_gpu; F=target/ahd/4k-e128.vvf; D=docs/evidence/ahd-002-g0
H=$(cat $D/lane-H.txt); M=$(cat $D/lane-M.txt); L=$(cat $D/lane-L.txt)
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) gpu=$(sha256sum $G | cut -c1-16)"
run() { # label, args
  local label=$1; shift
  (while true; do cat /sys/class/drm/card1/gt_act_freq_mhz; sleep 0.25; done) > $D/.freq & local fp=$!
  local r=$($G $F --repeats 3 "$@" 2>&1 | grep -E "^(exactness|gpu|Error)" | sed -E 's/exactness: (frame_hashes_wrong=[0-9]+).* lanes_with_coder_errors=([0-9]+).*/\1 coder_errors=\2/; s/gpu opt=\S+ lanes=([0-9]+) batch=[0-9]+ workgroup=([0-9]+) .*pixels_per_second=([0-9]+).*us_per_pixel_per_lane=([0-9.]+) lane_frames_per_s=([0-9.]+).*/lanes=\1 wg=\2 px_per_s=\3 us_per_px=\4 lane_fps=\5/' | tr '\n' ' ')
  kill $fp; wait $fp 2>/dev/null
  local f=$(awk '$1>300 {s+=$1; n++} END {printf "%.0f", n ? s/n : 0}' $D/.freq)
  echo "$label pkg_C=$(pkg) gpu_busy_MHz=$f | $r"
}
for round in 1 2; do
  for v in ${VARIANTS:-none sel rows sel,rows}; do
    o=""; [ $v != none ] && o="--opt $v"
    stats=$(MESA_SHADER_CACHE_DISABLE=true INTEL_DEBUG=cs $G $F --select ${M}x1 --repeats 1 $o 2>&1 | grep -E "^SIMD[0-9]+ shader" | head -1 | sed -E 's/^(SIMD[0-9]+) shader: ([0-9]+) instructions.* ([0-9]+) sends.*/\1 instr=\2 sends=\3/')
    echo "round=$round opt=$v | $stats"
    run "  H" --select ${H}x1 $o
    run "  M" --select ${M}x1 $o
    run "  L" --select ${L}x8 $o
    run "  natural505" $o
    run "  natural505-wg2" --workgroup 2 $o
  done
done
rm -f $D/.freq
echo "EXIT $(date -Is)"
