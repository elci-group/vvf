#!/usr/bin/env bash
# VVF-FDR-001 P0/P1 measurement pass: one run per row (bytes are
# deterministic; times are single runs except the tone-map rows, best of 5).
# Output: docs/evidence/fdr-phase0/*.tsv and *.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=docs/evidence/fdr-phase0
WORK=${FDR_WORK:-target/fdr-phase0}
mkdir -p "$OUT" "$WORK"
cargo build --release -p vvf-container --features fdr-experimental --example fdr_probe
P=target/release/examples/fdr_probe

{
  echo "# git $(git rev-parse --short HEAD) (+ uncommitted FDR module), $(rustc --version)"
  echo "# $(lscpu | grep 'Model name' | sed 's/  */ /g'), $(nproc) threads, governor $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)"
  echo "# $(uname -sr), power $(cat /sys/class/power_supply/AC*/online 2>/dev/null | head -1 | sed 's/1/mains/;s/0/battery/')"
} > "$OUT/environment.txt"

# 1. Representation contest on the §24 fixture and its stress variants (10-bit),
#    and the base fixture at 12 and 16 bits (FDR-E001-E009).
first=1
for src in fixture:{base,noise,discontinuous,saturated,moving-highlight,incoherent}:256:256:64:10 \
           fixture:base:256:256:64:12 fixture:base:256:256:64:16 fixture:noise:256:256:64:16; do
  if [ $first = 1 ]; then $P contest "$src"; first=0; else $P contest "$src" | tail -n +2; fi
done > "$OUT/contest-fixtures.tsv"

# 2. Bit-depth premium (FDR-H02) and the up-shifted 8-bit control.
{ $P premium base 256 256 64; $P premium noise 256 256 64 | tail -n +2; } > "$OUT/premium.tsv"

# 3. Fused vs materialised SDR output, and SDR from the base layer (FDR-E010).
{ echo "## base 10-bit"; $P tonemap base 256 256 64 10;
  echo "## noise 10-bit"; $P tonemap noise 256 256 64 10;
  echo "## base 16-bit"; $P tonemap base 256 256 64 16; } > "$OUT/tonemap.txt"

# 4. Comparators on the fixture: FFV1, libaom lossless, x265 lossless, x264
#    lossless (G,B,R planes relabelled as 4:4:4 Y,U,V: a lossless relabel).
cmp_row() { # name depth pixfmt codec-args...
  local name=$1 depth=$2 fmt=$3; shift 3
  local raw=$WORK/$name-$depth.raw enc=$WORK/$name-$depth-$1.mkv back=$WORK/$name-$depth-back.raw
  local t0 t1 bytes ok
  t0=$(date +%s.%N)
  ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt "$fmt" -s 256x256 -r 24 -i "$raw" "${@:2}" "$enc"
  t1=$(date +%s.%N)
  ffmpeg -hide_banner -loglevel error -y -i "$enc" -f rawvideo -pix_fmt "$fmt" "$back"
  bytes=$(stat -c %s "$enc"); ok=$(cmp -s "$raw" "$back" && echo yes || echo NO)
  printf '%s\t%s\t%s\t%s\t%.4f\t%.2f\t%s\n' "$name" "$depth" "$1" "$bytes" "$(echo "$bytes*8/(256*256*64)" | bc -l)" "$(echo "$t1-$t0" | bc -l)" "$ok"
}
{
  echo -e "fixture\tdepth\tcodec\tbytes\tbpp\tencode_s\texact"
  for name in base noise incoherent; do
    for depth in 10 12; do
      $P dump "$name" 256 256 64 "$depth" "$WORK/$name-$depth.raw"
      sha=$(sha256sum "$WORK/$name-$depth.raw" | cut -c1-16)
      echo "# $name-$depth sha256 $sha"
      g=gbrp${depth}le; y=yuv444p${depth}le
      cmp_row "$name" "$depth" "$g" ffv1 -c:v ffv1 -level 3 -context 1 -g 64
      cmp_row "$name" "$depth" "$g" libaom -c:v libaom-av1 -aom-params lossless=1 -cpu-used 4 -row-mt 1
      cmp_row "$name" "$depth" "$g" x265 -c:v libx265 -x265-params lossless=1:log-level=error -preset medium
      if [ "$depth" = 10 ]; then
        cmp_row "$name" "$depth" "$y" x264 -c:v libx264 -qp 0 -preset medium
      fi
    done
  done
} > "$OUT/comparators.tsv"

# 5. Real 8-bit footage (no genuine HDR source exists locally): do luminance
#    functions win on real content? Calibrated against VVF's v13 samples coder.
SRC4K=experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4
PHONE=test-assets/raw_iphone_footage.MOV
ffmpeg -hide_banner -loglevel error -y -ss 10 -i "$SRC4K" -frames:v 64 -vf "crop=512:512:1664:824" -f rawvideo -pix_fmt gbrp "$WORK/interview-crop512.raw"
ffmpeg -hide_banner -loglevel error -y -i "$SRC4K" -ss 10 -frames:v 64 -vf "scale=480:270:flags=area" -f rawvideo -pix_fmt gbrp "$WORK/interview-480x270.raw"
if [ -f "$PHONE" ]; then
  ffmpeg -hide_banner -loglevel error -y -i "$PHONE" -frames:v 64 -vf "crop=512:512:704:464" -f rawvideo -pix_fmt gbrp "$WORK/phone-crop512.raw"
fi
{
  $P contest "raw:$WORK/interview-crop512.raw:512:512:64:8:444:identity:bt709"
  $P contest "raw:$WORK/interview-480x270.raw:480:270:64:8:444:identity:bt709" | tail -n +2
  [ -f "$WORK/phone-crop512.raw" ] && $P contest "raw:$WORK/phone-crop512.raw:512:512:64:8:444:identity:bt709" | tail -n +2
} > "$OUT/contest-real8.tsv"

# 6. UHD streaming stress (FDR-E013): peak RSS and throughput.
for depth in 10 16; do
  /usr/bin/time -v $P stress base 3840 2160 8 "$depth" > "$WORK/stress-$depth.tsv" 2> "$WORK/stress-$depth.time"
  { cat "$WORK/stress-$depth.tsv"; grep -E "Maximum resident|Elapsed" "$WORK/stress-$depth.time"; } > "$OUT/stress-uhd-$depth.txt"
done
echo done
