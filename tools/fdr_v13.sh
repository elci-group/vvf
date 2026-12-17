#!/usr/bin/env bash
# VVF-FDR-001 §7: energy contexts and the blend predictor in the version 13
# samples coder (research modes 15-20) against modes 1/2. Bytes are
# deterministic; times are single runs (see the timing pass).
# Output: docs/evidence/fdr-v13/*.tsv and environment.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=docs/evidence/fdr-v13
WORK=${FDR_WORK:-target/fdr-phase0}
mkdir -p "$OUT" "$WORK"
cargo build --release -p vvf-container --example refined_probe
P=target/release/examples/refined_probe
SRC4K=experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4
PHONE=test-assets/raw_iphone_footage.MOV
HD=experiments/hdp-6HNFGLCaVFI/source/youtube-1080.mp4

{
  echo "# git $(git rev-parse --short HEAD) (+ uncommitted refined samples modes), $(rustc --version)"
  echo "# $(lscpu | grep 'Model name' | sed 's/  */ /g'), $(nproc) threads, governor $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)"
  echo "# $(uname -sr), power $(cat /sys/class/power_supply/AC*/online 2>/dev/null | head -1 | sed 's/1/mains/;s/0/battery/')"
} > "$OUT/environment.txt"

# name source seek frames filter
crop() {
  [ -f "$WORK/$1.raw" ] && return
  ffmpeg -hide_banner -loglevel error -y -ss "$3" -i "$2" -frames:v "$4" -vf "$5" -f rawvideo -pix_fmt gbrp "$WORK/$1.raw"
}
# Held out: not used to tune the FDR research coder.
crop held-interview-tl512 "$SRC4K" 10 64 "crop=512:512:0:0"
crop held-interview-t25 "$SRC4K" 25 64 "crop=512:512:1664:824"
crop held-interview-960 "$SRC4K" 10 32 "scale=960:540:flags=area"
[ -f "$PHONE" ] && crop held-phone-tl512 "$PHONE" 0 64 "crop=512:512:0:0"
[ -f "$PHONE" ] && crop held-phone-t7 "$PHONE" 6.7 64 "crop=512:512:1200:800"
crop held-hd-centre "$HD" 60 64 "crop=512:512:704:284"
crop held-hd-360 "$HD" 120 64 "scale=640:360:flags=area"

{
  printf 'source\tvariant\tmode\tbytes\tchange\tkeys\tencode_s\tdecode_s\texact\tbytes_no_cuts\tchange_no_cuts\n'
  # Development: the crops the FDR coder was tuned on.
  $P "$WORK/interview-crop512.raw" 512 512 64 dev-interview-crop512
  $P "$WORK/interview-480x270.raw" 480 270 64 dev-interview-480x270
  [ -f "$WORK/phone-crop512.raw" ] && $P "$WORK/phone-crop512.raw" 512 512 64 dev-phone-crop512
  $P "$WORK/held-interview-tl512.raw" 512 512 64 held-interview-tl512
  $P "$WORK/held-interview-t25.raw" 512 512 64 held-interview-t25
  $P "$WORK/held-interview-960.raw" 960 540 32 held-interview-960
  [ -f "$WORK/held-phone-tl512.raw" ] && $P "$WORK/held-phone-tl512.raw" 512 512 64 held-phone-tl512
  [ -f "$WORK/held-phone-t7.raw" ] && $P "$WORK/held-phone-t7.raw" 512 512 64 held-phone-t7
  $P "$WORK/held-hd-centre.raw" 512 512 64 held-hd-centre
  $P "$WORK/held-hd-360.raw" 640 360 64 held-hd-360
} | tee "$OUT/contest.tsv"
