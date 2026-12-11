#!/bin/bash
# VVF-IWC-001 P1 continued after the 21:58 reboot, on a quiet host.
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/iwc-work
B=/home/sal/vvf/target/msc-work
VVF=$W/vvf-iwc
M=$B/measure.py
T='%e %U %M'
src() {
  case $1 in
    iphone) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',1440,1920,7487,224400,128))"
            ffmpeg -v error -nostdin -i test-assets/raw_iphone_footage.MOV -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
            ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
for label in 4k iphone 4k30; do
  f=$W/$label-copy.vvf
  if [ ! -s $f ]; then
    mkdir -p $W/spill; rm -rf $W/spill/*
    echo "== $label copy encode $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
    ( ulimit -v 6291456; src $label | /usr/bin/time -f "$T" -o $W/$label-copy.enc.time $VVF encode - -o $f --tiled --memory-profile consumer \
       --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $W/spill --spill-quota 800000000 \
       --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --copy-blocks > $W/$label-copy.enc.log 2>&1 )
  fi
  echo "== $label $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
  echo "  copy  encode $(tail -1 $W/$label-copy.enc.time) bytes=$(stat -c %s $f) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $W/$label-copy.enc.log)"
  echo "  block encode $(tail -1 $B/$label-block.enc.time 2>/dev/null) bytes=$(stat -c %s $B/$label-block.vvf) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $B/$label-block.enc.log 2>/dev/null)"
  reps=3; [ $label = 4k30 ] && reps=2
  for rep in $(seq $reps); do
    echo "  block     $(python3 $M $VVF $B/$label-block.vvf 8)"
    echo "  copy      $(python3 $M $VVF $f 8)"
    echo "  block  P  $(python3 $M $VVF $B/$label-block.vvf 8 VVF_PROGRESSIVE=1)"
    echo "  copy   P  $(python3 $M $VVF $f 8 VVF_PROGRESSIVE=1)"
  done
  if [ $label != 4k30 ]; then
    echo "  split block:"; taskset -c 2 $W/ssa_phase1c $B/$label-block.vvf 0,1 2>&1 | tail -6 | sed 's/^/    /'
    echo "  split copy:";  taskset -c 2 $W/ssa_phase1c $f 0,1 2>&1 | tail -6 | sed 's/^/    /'
  fi
done
echo "== done $(date +%T)"
