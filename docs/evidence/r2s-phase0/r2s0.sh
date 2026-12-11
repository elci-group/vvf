#!/bin/bash
# IWC P1 batched copy (A/B, 5 repeats) + VVF-R2S-001 P0 attribution + quadtree ladder.
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/iwc-work
B=/home/sal/vvf/target/msc-work
M=$B/measure.py
F=$W/4k-copy.vvf
echo "== A/B 4k-copy $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
for rep in 1 2 3 4 5; do
  echo "  p1      P  $(python3 $M $W/vvf-iwc $F 8 VVF_PROGRESSIVE=1 2>/dev/null)"
  echo "  batched P  $(python3 $M $W/vvf-r2s $F 8 VVF_PROGRESSIVE=1 2>/dev/null)"
  echo "  p1         $(python3 $M $W/vvf-iwc $F 8 2>/dev/null)"
  echo "  batched    $(python3 $M $W/vvf-r2s $F 8 2>/dev/null)"
done
echo "== P0 profile, progressive, through measure.py $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
for rep in 1 2; do
  echo "  $(python3 $M $W/vvf-r2s $F 8 VVF_PROGRESSIVE=1 VVF_DECODE_PROFILE=1 2>$W/prof-$rep.txt)"; sed 's/^/    /' $W/prof-$rep.txt
done
echo "== P0 progressive to /dev/null (no hashing consumer) $(date +%T)"
for rep in 1 2 3; do
  /usr/bin/time -f "    wall=%e user=%U sys=%S rss_kb=%M" env VVF_PROGRESSIVE=1 $W/vvf-r2s decode $F -o /dev/null --workers 8 --max-output-bytes 4294967296 2>&1 | tail -1
done
echo "== P0 progressive, workers 1 (serial work) $(date +%T)"
/usr/bin/time -f "    wall=%e user=%U sys=%S" env VVF_PROGRESSIVE=1 VVF_DECODE_PROFILE=1 $W/vvf-r2s decode $F -o /dev/null --workers 1 --max-output-bytes 4294967296 2>&1 | sed 's/^/    /'
echo "== quadtree ladder $(date +%T)"
for f in 4k-block 4k-today iphone-block; do
  echo "-- $f"
  ( ulimit -v 4194304; taskset -c 2 $W/decode_ladder $B/$f.vvf --bricks 8 --rounds 3 --only block16+zflag+copy16,block16+zflag+copy8,block16+zflag+copy32,block16+zflag+copyquad 2>/dev/null )
done
echo "== done $(date +%T)"
