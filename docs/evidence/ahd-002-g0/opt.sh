#!/bin/bash
# VVF-AHD-002 L2 exploration: exact coder rewrites, one at a time and together.
# Per variant: compiled shader size (Mesa INTEL_DEBUG=cs, piped, never written), then exact
# timings for the heaviest brick alone, the median brick alone, and the natural window.
cd /home/sal/vvf
G=target/ahd/release/examples/brick_gpu; F=target/ahd/4k-e128.vvf; D=docs/evidence/ahd-002-g0
H=$(cat $D/lane-H.txt); M=$(cat $D/lane-M.txt)
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) gpu=$(sha256sum $G | cut -c1-16)"
for v in ${VARIANTS:-none pre sel norm word mul pre,sel,norm,word,mul}; do
  o=""; [ $v != none ] && o="--opt $v"
  stats=$(MESA_SHADER_CACHE_DISABLE=true INTEL_DEBUG=cs $G $F --select ${M}x1 --repeats 1 $o 2>&1 | grep -E "^SIMD[0-9]+ shader" | head -1 | sed -E 's/^(SIMD[0-9]+) shader: ([0-9]+) instructions\. ([0-9]+) loops.* ([0-9]+):([0-9]+) spills:fills, ([0-9]+) sends.*/\1 instr=\2 loops=\3 spills=\4 sends=\6/')
  echo "opt=$v | $stats"
  for sel in "${H}x1" "${M}x1" ""; do
    s=""; [ -n "$sel" ] && s="--select $sel"
    r=$($G $F --repeats 3 $s $o 2>&1 | grep -E "^(exactness|gpu|Error)" | sed -E 's/exactness: (frame_hashes_wrong=[0-9]+).* lanes_with_coder_errors=([0-9]+).*/\1 coder_errors=\2/; s/gpu opt=\S+ lanes=([0-9]+) .*pixels_per_second=([0-9]+).*us_per_pixel_per_lane=([0-9.]+) lane_frames_per_s=([0-9.]+).*/lanes=\1 px_per_s=\2 us_per_px=\3 lane_fps=\4/' | tr '\n' ' ')
    echo "  ${sel:-natural505} | $r"
  done
done
echo "EXIT $(date -Is)"
