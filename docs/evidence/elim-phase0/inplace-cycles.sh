#!/bin/bash
# VVF-ELIM-001 P1a, in-place reconstruction A/B: serial decode pinned to P-core 2, user cycles (pcount),
# 3 interleaved rounds, three files; every output hashed. base = batched copy spans (NX §12), new = in place.
N=/home/sal/vvf/target/nx; R=/home/sal/vvf/target/rt30
echo "== serial cycles $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
for round in 1 2 3; do
  for f in $R/full/4k-g.vvf $R/full/iphone-g.vvf $R/full/4k30-g.vvf; do
    for b in base inplace; do
      h=$(taskset -c 2 $R/tools/pcount $N/vvf-$b decode $f -o - --workers 1 --max-output-bytes 8589934592 2>$N/pc.txt | sha256sum | cut -c1-16)
      echo "r$round $(basename $f) $b out=$h $(tr '\n' ' ' < $N/pc.txt)"
    done
  done
  [ "$1" = quick ] && break
done
echo "== done $(date +%T)"
