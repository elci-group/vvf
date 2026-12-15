#!/usr/bin/env bash
# Historical (VVF-WEFT-001 W1/G14, 2026-12-10): ran in the standalone /home/sal/WEFT workspace
# against a frozen VVF snapshot. Now: `cargo build --release -p vvf-weft-cli` builds `weft` here.
# WEFT W0/W1 benchmark protocol (directive §23). Sequential, pinned to one CPU.
set -uo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
W="$HERE/target/release/weft"
E="$HERE/docs/weft/evidence/w1"
CPU="${CPU:-2}"
FIX="${FIX:-/home/sal/vvf/target/msc-work}"
FILES="${FILES:-4k-block 4k-today iphone-block 4k30-block 4k30-today}"
mkdir -p "$E"
pin() { taskset -c "$CPU" "$@"; }
{
  echo "date_utc=$(date -u +%FT%TZ)"
  echo "weft_tree=$(cd "$HERE" && find crates Cargo.toml Cargo.lock -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-16)"
  cat "$HERE/.baseline/vvf/PROVENANCE"
  rustc --version; echo "profile=release (opt-level 3, debug=1, no LTO, default target-cpu)"
  echo "cpu=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2-) pinned_to=$CPU"
  uname -sr; uptime
  for f in $FILES; do echo "input $f $(stat -c %s "$FIX/$f.vvf") $(head -c 16777216 "$FIX/$f.vvf" | sha256sum | cut -c1-16)(first16MiB)"; done
} > "$E/host.txt"
cd "$FIX"
: > "$E/compare-ac.jsonl"
for f in $FILES; do
  pin "$W" compare "$f.vvf" --runs 5 --no-ref --no-pipeline --json >> "$E/compare-ac.jsonl" 2>> "$E/compare-ac.err"
  echo "$f $(uptime)" >> "$E/load.txt"
done
for f in 4k-block 4k-today iphone-block; do
  pin "$W" compare "$f.vvf" --runs 1 >> "$E/compare-abc.txt" 2>&1
done
pin "$W" verify 4k-block.vvf > "$E/verify-4k-block.txt" 2>&1
pin "$W" verify 4k-today.vvf --programme-only > "$E/verify-4k-today-programme.txt" 2>&1
: > "$E/samples.txt"
for f in $FILES; do
  pin "$W" samples "$f.vvf" >> "$E/samples.txt" 2>&1
  echo "$f $(uptime)" >> "$E/load.txt"
done
echo done >> "$E/load.txt"
