#!/bin/bash
cd /home/sal/vvf
P=target/release/examples/decode_ladder
ONLY=block16+zflag,block16+zflag+zblock,block16+zflag+copy,block16+zflag+copy+zblock,block8+zflag+copy+zblock,block32+zflag+copy+zblock
for f in 4k-block iphone-block 4k-today; do
  echo "== $f $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg)"
  ( ulimit -v 4194304; taskset -c 2 $P target/msc-work/$f.vvf --bricks 8 --rounds 3 --only $ONLY 2>/dev/null )
done
echo "== done $(date +%T)"
