#!/usr/bin/env bash
# Historical (VVF-WEFT-001 W1/G14, 2026-12-10): ran in the standalone /home/sal/WEFT workspace
# against a frozen VVF snapshot. Now: `cargo build --release -p vvf-weft-cli` builds `weft` here.
# End-to-end measurement of the frame-carry port in vvf-decoder (VVF-WEFT-001 D2):
# full `vvf decode -o -` with carry on vs VVF_NO_CARRY=1, alternating order,
# every output hashed. Writes TSV rows: file workers carry run wall_s maxrss_kib sha256.
set -uo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
V="${V:-/home/sal/vvf/target/weft-port/release/vvf}"
E="$HERE/docs/weft/evidence/port"
FIX="${FIX:-/home/sal/vvf/target/msc-work}"
RUNS="${RUNS:-3}"
mkdir -p "$E"
OUT="$E/decode.tsv"
{ echo "date_utc=$(date -u +%FT%TZ) binary=$V $(sha256sum "$V" | cut -c1-16)"; git -C /home/sal/vvf rev-parse HEAD; git -C /home/sal/vvf status --short crates/vvf-decoder; uptime; } > "$E/host.txt"
[ -f "$OUT" ] || printf 'file\tworkers\tcarry\trun\twall_s\tmaxrss_kib\tsha256\n' > "$OUT"
one() { # file workers carry run
  local f=$1 w=$2 c=$3 r=$4 env=() pin=() t
  [ "$c" = off ] && env=(VVF_NO_CARRY=1)
  [ "$w" = 1 ] && pin=(taskset -c 2)
  t="$E/.time.$$"
  sha=$(/usr/bin/env "${env[@]}" /usr/bin/time -f '%e %M' -o "$t" "${pin[@]}" "$V" decode "$FIX/$f.vvf" -o - --workers "$w" --max-output-bytes 8589934592 2>>"$E/stderr.log" | sha256sum | cut -c1-64)
  read -r wall rss < <(tail -1 "$t"); rm -f "$t"
  if [ "$sha" = e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 ]; then echo "empty output: $f $w $c $r" >> "$E/load.txt"; echo "empty output: $f $w $c" >&2; exit 1; fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$f" "$w" "$c" "$r" "$wall" "$rss" "$sha" >> "$OUT"
}
for spec in $SPECS; do   # file:workers
  f=${spec%%:*}; w=${spec##*:}
  for r in $(seq 1 "$RUNS"); do
    if [ $((r % 2)) = 1 ]; then one "$f" "$w" on "$r"; one "$f" "$w" off "$r"; else one "$f" "$w" off "$r"; one "$f" "$w" on "$r"; fi
  done
  echo "$spec $(uptime)" >> "$E/load.txt"
done
echo done >> "$E/load.txt"
