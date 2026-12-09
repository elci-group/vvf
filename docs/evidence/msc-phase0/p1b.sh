#!/bin/bash
# P1 continued after the reboot; everything kept in target/msc-work.
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/msc-work
M=$W/measure.py
T='%e %U %M'
src() {
  case $1 in
    4k)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
          ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
          ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
enc() { # label name extra-flags
  f=$W/$2.vvf; rm -f $f; mkdir -p $W/spill; rm -rf $W/spill/*
  echo "== encode $2 $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
  ( ulimit -v 6291456; src $1 | /usr/bin/time -f "$T" -o $W/$2.enc.time $W/vvf-p1 encode - -o $f --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $W/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 $3 > $W/$2.enc.log 2>&1 )
  echo "  encode $(tail -1 $W/$2.enc.time) bytes=$(stat -c %s $f) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $W/$2.enc.log)"
}
echo "== P2 (fast predictions) decode check, 4k-block $(date +%T)"
for rep in 1 2; do
  echo "  p1 block   $(python3 $M $W/vvf-p1 $W/4k-block.vvf 8)"
  echo "  p2 block   $(python3 $M $W/vvf-p2 $W/4k-block.vvf 8)"
  echo "  p1 block P $(python3 $M $W/vvf-p1 $W/4k-block.vvf 8 VVF_PROGRESSIVE=1)"
  echo "  p2 block P $(python3 $M $W/vvf-p2 $W/4k-block.vvf 8 VVF_PROGRESSIVE=1)"
done
enc 4k 4k-today ""
echo "== workers $(date +%T)"
for rep in 1 2; do
  for w in 1 2 4 6 8 10 12; do
    echo "  today w=$w  $(python3 $M $W/vvf-p1 $W/4k-today.vvf $w)"
    echo "  block w=$w  $(python3 $M $W/vvf-p2 $W/4k-block.vvf $w)"
  done
done
enc 4k30 4k30-block "--block-samples"
enc 4k30 4k30-today ""
echo "== 30 s decodes $(date +%T)"
for rep in 1 2; do
  echo "  today        $(python3 $M $W/vvf-p1 $W/4k30-today.vvf 8)"
  echo "  block p1     $(python3 $M $W/vvf-p1 $W/4k30-block.vvf 8)"
  echo "  block p2     $(python3 $M $W/vvf-p2 $W/4k30-block.vvf 8)"
  echo "  today P      $(python3 $M $W/vvf-p1 $W/4k30-today.vvf 8 VVF_PROGRESSIVE=1)"
  echo "  block p2 P   $(python3 $M $W/vvf-p2 $W/4k30-block.vvf 8 VVF_PROGRESSIVE=1)"
done
echo "== done $(date +%T)"
