#!/bin/bash
# VVF-DMST-001 P1 measurement, part 2 (2026-12-11): --shift-error 8, 16, 32, frame renders,
# and the playback timings of every level (replaces part 1's phase C, which was stopped before it ran).
# Binary pinned at target/dmst/vvf. Encodes use the playback settings of
# VVF-ELIM-001 (RT30 flags + --no-programme); lossless baselines are ELIM's
# target/nx/*-np.vvf.
#  A. lossless identity: 4K 128 f re-encoded without --shift-error must equal target/nx/4k-np.vvf
#  B. shift encodes (4k, iphone: e2, e4; 4k30: e2, e4): bytes, encode time, verify vs source (max error, PSNR)
#  C. pacer, cool start (package <= 50 C, cap 600 s, no weft), progressive decode, 8 workers, rotated order
cd /home/sal/vvf
N=/home/sal/vvf/target/dmst; X=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
src() {
  case $1 in
    iphone) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',1440,1920,7487,224400,128))"
            ffmpeg -v error -nostdin -i test-assets/raw_iphone_footage.MOV -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k)     python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
            ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
            ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
enc() { # label out extra...
  local label=$1 out=$2; shift 2; mkdir -p $N/spill; rm -rf "${N:?}"/spill/*
  rm -f "$out"
  ( ulimit -v 6291456; src $label | /usr/bin/time -f "%e %U %M" -o $out.time $N/vvf encode - -o $out --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $N/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --copy-edge 8 --cut-rule none --golomb --no-programme "$@" > $out.log 2>&1 )
  echo "  $(basename $out) bytes=$(stat -c %s $out 2>/dev/null) wall/user/rss_kib=$(cat $out.time | tail -1) $(grep -o 'Error.*\|error.*' $out.log | head -1)"
}
ver() { # label file error
  local v=$( ( ulimit -v 6291456; src $1 | $N/vvf verify $2 --source - --max-error $3 --workers 8 --max-output-bytes 8589934592 2>&1 ) | tail -2 | tr '\n' ' ')
  echo "  verify $(basename $2): $(echo "$v" | grep -o 'max_error=[0-9]* mse=[0-9.e-]* psnr=[0-9.inf]*') $(echo "$v" | grep -o 'valid.*\|invalid.*\|Error.*' | head -1)"
}

# Wait for part 1's encodes, then stop it before its timing phase.
while ! grep -q "== C1" docs/evidence/dmst-p1/measure.txt; do sleep 10; done
kill -TERM -${PART1_PGID:?} 2>/dev/null; sleep 3
echo "== start $(date '+%F %T') pkg=$(pkg)C load=$(cut -d' ' -f1-3 /proc/loadavg) (part 1 stopped before phase C)"
if [[ ${PHASES:-BRC} == *B* ]]; then
  echo "== B2. shift encodes 8, 16, 32 $(date +%T)"
  for label in 4k iphone 4k30; do
    for e in 8 16 32; do
      enc $label $N/$label-e$e.vvf --shift-error $e
      ver $label $N/$label-e$e.vvf $e
    done
  done
  rm -rf "${N:?}"/spill
fi
if [[ ${PHASES:-BRC} == *R* ]]; then
  echo "== R. renders $(date +%T)"
  V=docs/evidence/dmst-p1/frames; mkdir -p $V
  # Frame 100 of the 4K 128-frame clip: whole frame at 960x540 and a native 640x360 crop.
  ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 \
    | tail -c +$((100*3840*2160*3+1)) | head -c $((3840*2160*3)) > $N/f-src.raw
  for e in 2 4 8 16 32; do $N/vvf decode $N/4k-e$e.vvf -o - --start 100 --end 101 --workers 8 --max-output-bytes 8589934592 2>/dev/null | tail -c +25 > $N/f-e$e.raw; done
  for t in src e2 e4 e8 e16 e32; do
    ffmpeg -v error -nostdin -y -f rawvideo -pix_fmt rgb24 -s 3840x2160 -i $N/f-$t.raw -vf scale=960:540:flags=area $V/4k-f100-$t-small.png
    ffmpeg -v error -nostdin -y -f rawvideo -pix_fmt rgb24 -s 3840x2160 -i $N/f-$t.raw -vf crop=${CROP:-640:360:1600:700} $V/4k-f100-$t-crop.png
  done
  python3 - "$N" <<'PY'
import sys
N=sys.argv[1]; src=open(f"{N}/f-src.raw","rb").read()
for e in (2,4,8,16,32):
    d=open(f"{N}/f-e{e}.raw","rb").read()
    diffs=[abs(a-b) for a,b in zip(src[::7],d[::7])]
    print(f"  frame 100 e{e}: mean |err| {sum(diffs)/len(diffs):.3f}, share of samples off {100*sum(1 for x in diffs if x)/len(diffs):.1f}%, max {max(diffs)}")
PY
  rm -f $N/f-*.raw
  # Side-by-side motion: 640x360 native crops, source | e8 / e16 | e32, all 128 frames.
  for e in 8 16 32; do rm -f $N/p$e; mkfifo $N/p$e; ($N/vvf decode $N/4k-e$e.vvf -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | tail -c +25 > $N/p$e) & done
  ffmpeg -v error -nostdin -y \
    -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 \
    -f rawvideo -pix_fmt rgb24 -s 3840x2160 -r 24 -i $N/p8 \
    -f rawvideo -pix_fmt rgb24 -s 3840x2160 -r 24 -i $N/p16 \
    -f rawvideo -pix_fmt rgb24 -s 3840x2160 -r 24 -i $N/p32 \
    -filter_complex "[0:v]trim=end_frame=128,setpts=PTS-STARTPTS,format=rgb24,crop=${CROP:-640:360:1600:700}[a];[1:v]crop=${CROP:-640:360:1600:700}[b];[2:v]crop=${CROP:-640:360:1600:700}[c];[3:v]crop=${CROP:-640:360:1600:700}[d];[a][b][c][d]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0[v]" \
    -map "[v]" -frames:v 128 -c:v libx264 -crf 8 -preset slow -pix_fmt yuv444p $V/4k-src-e8-e16-e32.mp4
  wait; rm -f $N/p8 $N/p16 $N/p32
  echo "  rendered $(ls $V | wc -l) files"
fi
if [[ ${PHASES:-BRC} == *C* ]]; then
  cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 240 ]; }; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
  run() { # tag file
    local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
    local p=$( /usr/bin/time -o $N/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $N/vvf decode $2 -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | $R/tools/pacer )
    echo "$1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $N/pt.txt) user=$(cut -d' ' -f2 $N/pt.txt) rss_mib=$(( $(cut -d' ' -f3 $N/pt.txt) / 1024 )) end_C=$(pkg) | $p"
  }
  file() { [ $2 = e0 ] && echo $X/$1-np.vvf || echo $N/$1-$2.vvf; }
  echo "== C1. pacer 4K 128 f $(date +%T)"
  for order in "e0 e2 e4 e8 e16 e32" "e32 e16 e8 e4 e2 e0"; do for e in $order; do run "4k-$e" $(file 4k $e); done; done
  echo "== C2. pacer iPhone 128 f $(date +%T)"
  for order in "e0 e4 e16 e32" "e32 e16 e4 e0"; do for e in $order; do run "iphone-$e" $(file iphone $e); done; done
  echo "== C3. pacer 4K 30 s $(date +%T)"
  for order in "e0 e2 e4 e8 e16 e32" "e32 e16 e8 e4 e2 e0"; do for e in $order; do run "4k30-$e" $(file 4k30 $e); done; done
fi
echo "== done $(date '+%F %T')"
