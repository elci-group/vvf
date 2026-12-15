#!/bin/bash
# VVF-DME-001 G13/G14: in-process 4k30-g soak under dynamic, hashed every 10th pass.
# Usage: soak.sh MINUTES OUT.txt. Wait for mains before starting; abort on power
# loss so stopped time cannot be mistaken for sustained qualification time.
set -euo pipefail
cd /home/sal/vvf
M=${1:?usage: soak.sh MINUTES OUT.txt}
OUT=${2:?usage: soak.sh MINUTES OUT.txt}
POWER=/sys/class/power_supply/AC0/online
while [[ $(cat "$POWER") != 1 ]]; do sleep 5; done
printf 'start %s minutes=%s\n' "$(date --iso-8601=seconds)" "$M" > "$OUT.pauses"
sha256sum target/dme/dme_soak target/rt30/full/4k30-g.vvf >> "$OUT.pauses"
target/dme/dme_soak target/rt30/full/4k30-g.vvf --minutes "$M" --envelope dynamic --hash-every 10 \
  --expect 60e02026d96e893e --log "${OUT%.txt}-governor.txt" > "$OUT" 2>&1 &
pid=$!
trap 'kill -TERM "$pid" 2>/dev/null || true' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
power_lost=0
while kill -0 "$pid" 2>/dev/null; do
  if [[ $(cat "$POWER") != 1 ]]; then
    printf 'abort %s reason=power-loss\n' "$(date --iso-8601=seconds)" >> "$OUT.pauses"
    power_lost=1
    kill -TERM "$pid" 2>/dev/null || true
    break
  fi
  sleep 5
done
status=0
wait "$pid" || status=$?
trap - EXIT
if (( power_lost )); then status=1; fi
printf 'end %s exit=%s\n' "$(date --iso-8601=seconds)" "$status" >> "$OUT.pauses"
exit "$status"
