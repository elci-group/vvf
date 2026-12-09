#!/bin/bash
# VVF-MSC-001 P1: block-samples whole-file encodes against today's files.
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/msc-work
VVF=$W/vvf-p1
S=/tmp/claude-1000/s/450856349412/scratchpad
T='%e %U %M'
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
for label in ${LABELS:-4k iphone}; do
  f=$W/$label-block.vvf; rm -f $f; mkdir -p $W/spill; rm -rf $W/spill/*
  echo "== $label block-samples encode $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
  ( ulimit -v 6291456; src $label | /usr/bin/time -f "$T" -o $W/$label-block.enc.time $VVF encode - -o $f --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $W/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --block-samples > $W/$label-block.enc.log 2>&1 )
  echo "  encode $(tail -1 $W/$label-block.enc.time) bytes=$(stat -c %s $f) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $W/$label-block.enc.log)"
  case $label in iphone) ref=$S/reseg/iphone-s64.vvf;; 4k) ref=$S/reseg/4k-s64.vvf;; 4k30) ref=$S/pdr/4k-30s-s64.vvf;; esac
  echo "  reference bytes=$(stat -c %s $ref)"
  for rep in 1 2; do
    echo "  today     $(python3 $W/measure.py $VVF $ref 8)"
    echo "  block     $(python3 $W/measure.py $VVF $f 8)"
    echo "  today  P  $(python3 $W/measure.py $VVF $ref 8 VVF_PROGRESSIVE=1)"
    echo "  block  P  $(python3 $W/measure.py $VVF $f 8 VVF_PROGRESSIVE=1)"
  done
  if [ $label != 4k30 ]; then
    echo "  split today:"; taskset -c 2 $W/ssa_phase1c $ref 0,1 2>&1 | tail -5 | sed 's/^/    /'
    echo "  split block:"; taskset -c 2 $W/ssa_phase1c $f 0,1 2>&1 | tail -6 | sed 's/^/    /'
  fi
done
echo "== done $(date +%T)"
