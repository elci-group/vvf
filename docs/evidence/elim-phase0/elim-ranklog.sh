#!/bin/bash
# VVF-ELIM-001 Phase 0: per-brick programme vs samples sizes and times (--rank-log; changes nothing),
# RT30 research settings, three clips. Outputs are compared byte for byte with RT30's files, then deleted.
cd /home/sal/vvf
B=/home/sal/vvf/target/release/vvf; N=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30/full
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
for label in 4k iphone 4k30; do
  f=$N/$label-rank.vvf; rm -f $f; mkdir -p $N/spill; rm -rf $N/spill/*
  echo "== $label $(date +%T) free=$(df -h / | awk 'NR==2{print $4}')"
  ( ulimit -v 6291456; src $label | /usr/bin/time -f "%e %U %M" -o $N/$label-rank.time $B encode - -o $f --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $N/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --copy-edge 8 --cut-rule none --golomb \
     --rank-log $N/$label-rank.tsv > $N/$label-rank.log 2>&1 )
  echo "  encode $(cat $N/$label-rank.time) $(grep -o 'candidates.*' $N/$label-rank.log | cut -c1-120)"
  cmp -s $f $R/$label-g.vvf && echo "  identical to $label-g.vvf" || echo "  DIFFERS from $label-g.vvf"
  rm -f $f
done
rm -rf $N/spill; echo "== done $(date +%T)"
