#!/usr/bin/env bash
# VVF-FDR-001 §7: whole-clip tiled encodes, version 13 samples candidates
# (modes 1/2) against --refined-samples both (modes 19/20), each verified
# against its source. Settings as RT30's full/enc.sh without the research
# block modes. Output: target/fdr-v13/full/*.{vvf,time,log,verify}.
set -uo pipefail
cd "$(dirname "$0")/.."
B=target/release/vvf
W=target/fdr-v13/full
mkdir -p "$W"
src() {
  case $1 in
    iphone) python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',1440,1920,7487,224400,128))"
            ffmpeg -v error -nostdin -i test-assets/raw_iphone_footage.MOV -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
    4k30)   python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,720))"
            ffmpeg -v error -nostdin -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 ;;
  esac
}
for label in ${CLIPS:-iphone 4k30}; do
  for tag in ${TAGS:-v13 refined}; do
    extra=(); [ "$tag" = refined ] && extra=(--refined-samples both)
    f=$W/$label-$tag.vvf; rm -f "$f"; mkdir -p "$W/spill"; rm -rf "$W"/spill/*
    ( ulimit -v 6291456; src $label | /usr/bin/time -f "%e %U %M" -o "$W/$label-$tag.time" $B encode - -o "$f" --tiled --memory-profile consumer \
       --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir "$W/spill" --spill-quota 800000000 \
       --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 "${extra[@]}" > "$W/$label-$tag.log" 2>&1 )
    echo "$label $tag encode exit $? $(stat -c %s "$f" 2>/dev/null) bytes $(cat "$W/$label-$tag.time")"
    ( ulimit -v 6291456; src $label | /usr/bin/time -f "%e %U %M" -o "$W/$label-$tag.verify.time" $B verify "$f" --source - \
       --workers 8 --window-frames 8 --max-work 100000000000 --max-output-bytes 4294967296 > "$W/$label-$tag.verify" 2>&1 )
    echo "$label $tag verify exit $? $(tail -1 "$W/$label-$tag.verify") $(cat "$W/$label-$tag.verify.time")"
  done
done
rm -rf "$W/spill"
