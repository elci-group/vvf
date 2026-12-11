#!/bin/bash
# Batched copy spans A/B. Part 1: serial decode pinned to P-core 2, user cycles (pcount), 3 interleaved rounds.
# Part 2: progressive 8-worker decode, output discarded, 5 interleaved pairs. Every output hashed.
S=/tmp/claude-1000/s/200364233588/scratchpad; R=/home/sal/vvf/target/rt30; W=/home/sal/vvf/target/r2s-work
files="$R/full/4k-g.vvf $W/4k-c8.vvf $R/full/iphone-g.vvf"
echo "== part 1, serial cycles $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
for round in 1 2 3; do
  for f in $files; do
    for b in base new; do
      h=$(taskset -c 2 $R/tools/pcount $S/vvf-$b decode $f -o - --workers 1 --max-output-bytes 4294967296 2>$S/pc.txt | sha256sum | cut -c1-16)
      echo "r$round $(basename $f) $b out=$h $(tr '\n' ' ' < $S/pc.txt)"
    done
  done
done
echo "== part 2, progressive w8 $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
for round in 1 2 3 4 5; do
  for b in base new; do
    /usr/bin/time -o $S/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $S/vvf-$b decode $R/full/4k-g.vvf -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | sha256sum | cut -c1-16 > $S/h.txt
    echo "r$round 4k-g $b wall=$(cut -d' ' -f1 $S/t.txt) user=$(cut -d' ' -f2 $S/t.txt) rss_mib=$(( $(cut -d' ' -f3 $S/t.txt) / 1024 )) out=$(cat $S/h.txt)"
  done
done
echo "== done $(date +%T)"
