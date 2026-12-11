#!/bin/bash
# VVF-DME-001 G13/G14: in-process soak (dme_soak) on 4k30-g under `dynamic`, hashed every 10th pass.
# Usage: soak.sh MINUTES OUT.txt. The soak is paused (SIGSTOP) while the laptop is off mains and resumed
# when mains returns; pauses are logged in OUT.txt.pauses. It is not a timing run.
cd /home/sal/vvf
M=$1; OUT=$2
target/dme/dme_soak target/rt30/full/4k30-g.vvf --minutes "$M" --envelope dynamic --hash-every 10 \
  --expect 60e02026d96e893e --log "${OUT%.txt}-governor.txt" > "$OUT" 2>&1 &
pid=$!; paused=0
while kill -0 $pid 2>/dev/null; do
  a=$(cat /sys/class/power_supply/AC*/online)
  if [ "$a" != 1 ] && [ $paused = 0 ]; then kill -STOP $pid; paused=1; echo "pause $(date +%T) bat=$(cat /sys/class/power_supply/BAT0/capacity)" >> "$OUT.pauses"; fi
  if [ "$a" = 1 ] && [ $paused = 1 ]; then kill -CONT $pid; paused=0; echo "resume $(date +%T)" >> "$OUT.pauses"; fi
  sleep 5
done
wait $pid; echo "exit=$?" >> "$OUT.pauses"
