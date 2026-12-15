#!/usr/bin/env bash
# Historical (VVF-WEFT-001 W1/G14, 2026-12-10): ran in the standalone /home/sal/WEFT workspace
# against a frozen VVF snapshot. Now: `cargo build --release -p vvf-weft-cli` builds `weft` here.
# G14 protocol: A (VVF), C (WEFT fused), D1/D2 (direct Rust) interleaved, 5 runs, pinned.
set -uo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
W="${W:-$HERE/target/release/weft}"
E="$HERE/docs/weft/evidence/g14"
CPU="${CPU:-0}"
FIX="${FIX:-/home/sal/vvf/target/msc-work}"
FILES="${FILES:-4k-block 4k-today iphone-block 4k30-block 4k30-today}"
mkdir -p "$E"
{ echo "date_utc=$(date -u +%FT%TZ) cpu=$CPU binary=$W"; sha256sum "$W" | cut -c1-16; uptime; } > "$E/host.txt"
cd "$FIX"
: > "$E/compare-acd.jsonl"
for f in $FILES; do
  taskset -c "$CPU" "$W" compare "$f.vvf" --runs 5 --no-ref --no-pipeline --json >> "$E/compare-acd.jsonl" 2>> "$E/compare-acd.err"
  echo "$f $(uptime)" >> "$E/load.txt"
done
echo done >> "$E/load.txt"
