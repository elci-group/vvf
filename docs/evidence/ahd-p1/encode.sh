#!/bin/bash
# AHD P1: the 128-frame 4K clip (t = 10 s) with RT30's research settings, at 256² and 128² tiles,
# both with the frozen binary, so the tile edge is the only difference.
cd /home/sal/vvf
B=target/ahd/vvf-b0; O=target/ahd; S=$O/spill
for edge in 256 128; do
  f=$O/4k-e$edge.vvf; rm -f $f; mkdir -p $S; rm -rf $S/*
  ( ulimit -v 6291456
    { python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
      ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1; } |
    /usr/bin/time -f "%e %U %M" -o $O/enc-e$edge.time $B encode - -o $f --tiled --memory-profile consumer \
      --workers 8 --tile-edge $edge --window-frames 8 --span-frames 64 --spill-dir $S --spill-quota 800000000 \
      --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --copy-edge 8 --cut-rule none --golomb > $O/enc-e$edge.txt 2>&1 )
  echo "e$edge wall_user_rss=$(cat $O/enc-e$edge.time) bytes=$(stat -c %s $f) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $O/enc-e$edge.txt)"
done
rm -rf $S
