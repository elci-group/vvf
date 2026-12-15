#!/bin/bash
# VVF-DMST-001 performance telemetry (2026-12-11): a transcode matrix over the
# --shift-error levels, then the decode speed of each level.
#  T. transcodes: decode IN (level s) | encode OUT (level t), for
#     s = 0 (lossless) and every t; t = s for every s > 0; and t < s.
#     Per run: each stage's wall, user CPU and peak RSS; output bytes and
#     sha256; quality against the original source and against IN; a 1 s
#     telemetry trace (system CPU, MemAvailable, package temperature, vvf
#     RSS). 0 -> t must be byte-identical to the direct encode of the source.
#  D. decode speed: each level's file, progressive, 8 workers, into pacer;
#     cool start (package <= 50 C, cap 120 s), 3 rotated rounds.
# Env: CLIP=4k (128 frames; 4k30 = 30 s), LEVELS="0 2 4 8 16 32 64", PHASES=TD,
#      ROWS="s:t ..." to run only those transcodes (e.g. a re-run of rows a busy host spoilt).
cd /home/sal/vvf
CLIP=${CLIP:-4k}; LEVELS=${LEVELS:-0 2 4 8 16 32 64}
N=/home/sal/vvf/target/dmst; X=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30
VVF=$N/vvf
OUT=docs/evidence/dmst-p1/transcode/$(date +%Y%m%d-%H%M%S)-$CLIP
mkdir -p $OUT $N/tx
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
src() {
  case $1 in
    4k)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
          ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
          ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
level_file() { [ "$1" = 0 ] && echo $X/$CLIP-np.vvf || echo $N/$CLIP-e$1.vvf; }
ENC_FLAGS=(--tiled --memory-profile consumer --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64
  --spill-dir $N/tx/spill --spill-quota 800000000 --no-span-overlap --max-work 100000000000
  --max-output-bytes 4294967296 --copy-edge 8 --cut-rule none --golomb --no-programme)
DEC_FLAGS=(--workers 8 --max-output-bytes 8589934592)
# 1 Hz trace until the file $1.stop exists: time, system CPU %, MemAvailable MiB, package C, vvf RSS MiB.
trace() {
  local log=$1 prev=($(head -1 /proc/stat)); echo -e "time\tcpu_pct\tmem_avail_mib\tpkg_c\tvvf_rss_mib" > $log
  while [ ! -e $log.stop ]; do
    sleep 1
    local cur=($(head -1 /proc/stat))
    local idle=$(( (cur[4] + cur[5]) - (prev[4] + prev[5]) )) total=0 i
    for i in 1 2 3 4 5 6 7 8; do total=$(( total + cur[i] - prev[i] )); done
    prev=("${cur[@]}")
    local rss=$(ps -C vvf -o rss= | awk '{s += $1} END {print int(s / 1024)}')
    echo -e "$(date +%T)\t$(( total > 0 ? 100 * (total - idle) / total : 0 ))\t$(( $(awk '/MemAvailable/ {print $2}' /proc/meminfo) / 1024 ))\t$(pkg)\t$rss" >> $log
  done
  rm -f $log.stop
}
quality() { # file, against: a level or "source"; prints max_error psnr
  if [ "$2" = source ]; then
    ( ulimit -v 6291456; src $CLIP | $VVF verify $1 --source - --max-error 255 "${DEC_FLAGS[@]}" 2>&1 )
  else
    ( ulimit -v 6291456; $VVF decode $(level_file $2) -o - "${DEC_FLAGS[@]}" 2>/dev/null | $VVF verify $1 --source - --max-error 255 "${DEC_FLAGS[@]}" 2>&1 )
  fi | grep -o 'mse=[0-9.e-]* psnr=[0-9.inf]*' | tail -1
}
echo "== start $(date '+%F %T') clip=$CLIP levels=[$LEVELS] pkg=$(pkg)C load=$(cut -d' ' -f1-3 /proc/loadavg) mem_avail_mib=$(( $(awk '/MemAvailable/ {print $2}' /proc/meminfo) / 1024 ))" | tee $OUT/run.txt
printf 'from\tto\tkind\tbytes\tvs_lossless\tdec_wall_s\tdec_user_s\tdec_rss_mib\tenc_wall_s\tenc_user_s\tenc_rss_mib\tpsnr_vs_source\tmse_vs_source\tpsnr_vs_input\tmse_vs_input\tidentical_to_direct\tstart_C\tend_C\tsha256_16\n' > $OUT/transcode.tsv
lossless=$(stat -c %s $(level_file 0))
if [[ ${PHASES:-TD} == *T* ]]; then
  for s in $LEVELS; do
    for t in $LEVELS; do
      if [ $s = 0 ]; then kind=from-lossless
      elif [ $t = $s ]; then kind=same
      elif [ $t -lt $s ]; then kind=lower
      else continue; fi
      if [ -n "${ROWS:-}" ] && [[ " $ROWS " != *" $s:$t "* ]]; then continue; fi
      tag=e$s-to-e$t; o=$N/tx/$tag.vvf; rm -f $o; mkdir -p $N/tx/spill; rm -rf "${N:?}"/tx/spill/*
      extra=(); [ $t != 0 ] && extra=(--shift-error $t)
      t0=$(pkg); trace $OUT/$tag.trace.tsv & tp=$!
      ( ulimit -v 6291456
        /usr/bin/time -o $N/tx/dec.time -f "%e %U %M" $VVF decode $(level_file $s) -o - "${DEC_FLAGS[@]}" 2>$N/tx/dec.err \
          | /usr/bin/time -o $N/tx/enc.time -f "%e %U %M" $VVF encode - -o $o "${ENC_FLAGS[@]}" "${extra[@]}" > $N/tx/enc.log 2>&1 )
      touch $OUT/$tag.trace.tsv.stop; wait $tp
      read dw du dr < $N/tx/dec.time; read ew eu er < $N/tx/enc.time
      bytes=$(stat -c %s $o 2>/dev/null || echo 0)
      pct=$(awk -v b=$bytes -v l=$lossless 'BEGIN { printf "%+.1f%%", 100 * (b - l) / l }')
      qs=$(quality $o source); qi=$(quality $o $s)
      ident=-; if [ $s = 0 ]; then cmp -s $o $(level_file $t) && ident=yes || ident=NO; fi
      sha=$(sha256sum $o | cut -c1-16)
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $s $t $kind $bytes $pct \
        $dw $du $((dr / 1024)) $ew $eu $((er / 1024)) \
        $(sed -n 's/.*psnr=\([0-9.inf]*\).*/\1/p' <<<"$qs") $(sed -n 's/mse=\([0-9.e-]*\).*/\1/p' <<<"$qs") \
        $(sed -n 's/.*psnr=\([0-9.inf]*\).*/\1/p' <<<"$qi") $(sed -n 's/mse=\([0-9.e-]*\).*/\1/p' <<<"$qi") \
        $ident $t0 $(pkg) $sha >> $OUT/transcode.tsv
      { echo "== $tag $(date +%T) kind=$kind bytes=$bytes ($pct) decode wall/user/rss_kib=$dw/$du/$dr encode=$ew/$eu/$er"
        echo "   vs source: $qs | vs input: $qi | identical to direct: $ident | sha256 $sha"
        grep -iE "error|invalid" $N/tx/enc.log $N/tx/dec.err | head -3; } | tee -a $OUT/run.txt
      cp $N/tx/enc.log $OUT/$tag.encode.txt
      rm -f $o
    done
  done
  rm -rf "${N:?}"/tx/spill
fi
if [[ ${PHASES:-TD} == *D* ]]; then
  echo "== D. decode speed $(date +%T)" | tee -a $OUT/run.txt
  printf 'level\tround\tbytes\twall_s\tuser_s\trss_mib\tstart_C\tend_C\tload1\tpacer\n' > $OUT/decode.tsv
  cool() { local t0=$(date +%s); while [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 120 ]; do sleep 5; done; echo $(( $(date +%s) - t0 )); }
  fwd="$LEVELS"; rev=$(echo $LEVELS | tr ' ' '\n' | tac | tr '\n' ' ')
  r=0
  for order in "$fwd" "$rev" "$fwd"; do
    r=$((r + 1))
    for e in $order; do
      w=$(cool); tc=$(pkg); l=$(cut -d' ' -f1 /proc/loadavg)
      p=$( /usr/bin/time -o $N/tx/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $VVF decode $(level_file $e) -o - "${DEC_FLAGS[@]}" 2>/dev/null | $R/tools/pacer )
      read pw pu pr < $N/tx/pt.txt
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $e $r $(stat -c %s $(level_file $e)) $pw $pu $((pr / 1024)) $tc $(pkg) $l "$(echo $p | tr '\t' ' ')" >> $OUT/decode.tsv
      echo "   e$e round $r waited=${w}s wall=$pw user=$pu rss_kib=$pr start_C=$tc | $p" | tee -a $OUT/run.txt
    done
  done
fi
rm -rf "${N:?}"/tx
echo "== done $(date '+%F %T') -> $OUT" | tee -a $OUT/run.txt
