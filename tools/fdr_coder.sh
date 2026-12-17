#!/usr/bin/env bash
# VVF-FDR-001 noisy high-bit-depth coder pass: the P1 coder against each
# refinement and their combination, on fixtures, real 8-bit footage and UHD.
# Comparator bytes (FFV1, x265, x264, libaom) are in fdr-phase0/comparators.tsv.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=docs/evidence/fdr-coder
WORK=${FDR_WORK:-target/fdr-phase0}
mkdir -p "$OUT" "$WORK"
cargo build --release -p vvf-container --features fdr-experimental --example fdr_probe
P=target/release/examples/fdr_probe
{
  echo "# git $(git rev-parse --short HEAD) (+ uncommitted FDR module), $(rustc --version)"
  echo "# $(lscpu | grep 'Model name' | sed 's/  */ /g'), $(nproc) threads"
} > "$OUT/environment.txt"
first=1
for src in fixture:noise:256:256:64:{10,12,16} fixture:{base,incoherent}:256:256:64:{10,12} \
           fixture:{discontinuous,saturated,moving-highlight}:256:256:64:10 fixture:base:256:256:64:16; do
  if [ $first = 1 ]; then $P contest "$src"; first=0; else $P contest "$src" | tail -n +2; fi
done > "$OUT/contest-fixtures.tsv"
for f in interview-crop512 phone-crop512; do
  [ -f "$WORK/$f.raw" ] || { echo "missing $WORK/$f.raw: run tools/fdr_phase0.sh first" >&2; exit 1; }
done
{
  $P contest "raw:$WORK/interview-crop512.raw:512:512:64:8:444:identity:bt709"
  $P contest "raw:$WORK/interview-480x270.raw:480:270:64:8:444:identity:bt709" | tail -n +2
  $P contest "raw:$WORK/phone-crop512.raw:512:512:64:8:444:identity:bt709" | tail -n +2
} > "$OUT/contest-real8.tsv"
for depth in 10 16; do
  /usr/bin/time -v $P stress noise 3840 2160 8 "$depth" > "$WORK/cstress-$depth.tsv" 2> "$WORK/cstress-$depth.time"
  { cat "$WORK/cstress-$depth.tsv"; grep -E "Maximum resident|Elapsed" "$WORK/cstress-$depth.time"; } > "$OUT/stress-uhd-noise-$depth.txt"
done
echo done
