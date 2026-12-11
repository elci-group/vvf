#!/bin/bash
# VVF-ELIM-001 P1 measurement (2026-12-10). PHASES=ACD reruns the decoder-side phases. base = batched copy spans (target/nx/vvf-base);
# inplace = P1a in-place reconstruction + P1b --no-programme switch (target/nx/vvf-inplace).
#  A. encoder identity: inplace, RT30 settings, 4K 128 f, against target/rt30/full/4k-g.vvf
#  B. --no-programme encodes of the three clips: bytes, CPU, candidates; decode hash
#  C. serial cycles, 3 interleaved rounds (inplace-cycles.sh)
#  D. pacer, cool start (package <= 50 C, no weft): 4K 128 f base/inplace ABBA x4;
#     4K 30 s: base/g, inplace/g, inplace/no-programme, 2 rotated rounds
cd /home/sal/vvf
N=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30; E=docs/evidence/elim-phase0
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
  local label=$1 out=$2; shift 2; mkdir -p $N/spill; rm -rf $N/spill/*
  ( ulimit -v 6291456; src $label | /usr/bin/time -f "%e %U %M" -o $out.time $N/vvf-inplace encode - -o $out --tiled --memory-profile consumer \
     --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $N/spill --spill-quota 800000000 \
     --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 --copy-edge 8 --cut-rule none --golomb "$@" > $out.log 2>&1 )
  echo "  $(basename $out) bytes=$(stat -c %s $out) wall/user/rss_kib=$(cat $out.time) $(grep -o 'candidates.*' $out.log | cut -c1-110)"
}
PHASES=${PHASES:-ABCD}
if [[ $PHASES == *A* ]]; then
echo "== A. encoder identity $(date +%T) pkg=$(pkg)C"
enc 4k $N/4k-ip.vvf
cmp -s $N/4k-ip.vvf $R/full/4k-g.vvf && echo "  identical to 4k-g.vvf" || echo "  DIFFERS from 4k-g.vvf"
rm -f $N/4k-ip.vvf
fi
if [[ $PHASES == *B* ]]; then
echo "== B. --no-programme encodes $(date +%T)"
declare -A want=([4k]=921f3bf2750765c8 [iphone]=825007a10c6ac4af [4k30]=60e02026d96e893e)
for label in 4k iphone 4k30; do
  enc $label $N/$label-np.vvf --no-programme
  echo "  decode=$($N/vvf-inplace decode $N/$label-np.vvf -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | sha256sum | cut -c1-16) (want ${want[$label]}) g_bytes=$(stat -c %s $R/full/$label-g.vvf)"
done
rm -rf $N/spill
fi
if [[ $PHASES == *C* ]]; then
echo "== C. serial cycles $(date +%T)"
$E/inplace-cycles.sh | sed "s/^== done/== cycles done/"
fi
echo "== D1. pacer 4K 128 f, cool start $(date +%T)"
cool() { local t0=$(date +%s); while pgrep -x weft >/dev/null || { [ $(pkg) -gt 50 ] && [ $(( $(date +%s) - t0 )) -lt 900 ]; }; do sleep 5; done; echo "waited=$(( $(date +%s) - t0 ))s"; }
run() { # label binary file
  local w=$(cool); local tc=$(pkg); local l=$(cut -d' ' -f1 /proc/loadavg)
  local p=$( /usr/bin/time -o $N/pt.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $2 decode $3 -o - --workers 8 --max-output-bytes 8589934592 2>/dev/null | $R/tools/pacer )
  echo "$1 start_C=$tc load=$l $w wall=$(cut -d' ' -f1 $N/pt.txt) user=$(cut -d' ' -f2 $N/pt.txt) rss_mib=$(( $(cut -d' ' -f3 $N/pt.txt) / 1024 )) end_C=$(pkg) | $p"
}
for order in "base inplace" "inplace base" "base inplace" "inplace base"; do
  for b in $order; do run "$b" $N/vvf-$b $R/full/4k-g.vvf; done
done
echo "== D2. pacer 4K 30 s, cool start $(date +%T)"
for order in "b i n" "n i b"; do
  for c in $order; do
    case $c in
      b) run "base/g" $N/vvf-base $R/full/4k30-g.vvf ;;
      i) run "inplace/g" $N/vvf-inplace $R/full/4k30-g.vvf ;;
      n) run "inplace/no-programme" $N/vvf-inplace $N/4k30-np.vvf ;;
    esac
  done
done
echo "== done $(date +%T)"
