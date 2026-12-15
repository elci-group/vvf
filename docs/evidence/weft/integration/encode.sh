#!/bin/bash
# VVF-WEFT-001 §8: re-create the default-encoder test files (the W1 corpus in
# target/msc-work was deleted). Same protocol as docs/evidence/msc-phase0/p1b.sh,
# encoded by the pre-integration binary (HEAD 840e67e, built in a worktree).
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/weft-work
V=${V:-/home/sal/vvf-weft-wt/vvf-before}
E=/home/sal/vvf/docs/evidence/weft/integration
src() {
  case $1 in
    4k)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
          ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
          ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
enc() { # source name
  f=$W/$2.vvf; rm -f $f; mkdir -p $W/spill; rm -rf $W/spill/*
  echo "== encode $2 $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg) free=$(df --output=avail -h / | tail -1)"
  ( ulimit -v 6291456; src $1 | /usr/bin/time -f '%e %U %M' -o $W/$2.enc.time $V encode - -o $f --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $W/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 > $W/$2.enc.txt 2>&1 )
  echo "  encode wall_user_rss=$(tail -1 $W/$2.enc.time) bytes=$(stat -c %s $f) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $W/$2.enc.txt)"
  rm -rf $W/spill/*
}
for spec in ${SPECS:-4k:4k-today 4k30:4k30-today}; do enc ${spec%%:*} ${spec##*:}; done
echo done
