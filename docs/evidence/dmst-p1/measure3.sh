#!/bin/bash
# VVF-DMST-001 P1 measurement, part 3 (2026-12-11): --shift-error 64 and 128 for the human review
# (tools/review_shift.sh), encoded one at a time, each verified against the source.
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
echo "== start $(date '+%F %T') pkg=$(pkg)C load=$(cut -d' ' -f1-3 /proc/loadavg)"
for label in 4k 4k30; do
  for e in ${LEVELS:-64 128}; do
    enc $label $N/$label-e$e.vvf --shift-error $e
    ver $label $N/$label-e$e.vvf $e
  done
done
rm -rf "${N:?}"/spill
echo "== done $(date '+%F %T')"
